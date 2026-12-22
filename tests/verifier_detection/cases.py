"""Changes with one known defect, each beside a harmless change to the same code.

A case is (name, specialist, base files, defective files, harmless files). Files that a
revision does not name stay as they are in the base.

The checks were improved after a first run on CASES. HELD_OUT was written after that
and nothing was tuned on it, so its results say more about new code. After any tuning on
HELD_OUT, move its cases to CASES and write new ones.
"""
from textwrap import dedent


def case(name, role, path, base, defect, clean, **shared):
    text = lambda value: dedent(value).lstrip("\n")
    extra = {key.replace("__", "."): text(value) for key, value in shared.items()}
    return {"name": name, "role": role, "base": {path: text(base), **extra}, "defect": {path: text(defect)}, "clean": {path: text(clean)}}


CASES = [
    # Functional: a function that some input breaks.
    case("empty average", "functional", "stats.py", """
        def average(total: int, count: int) -> int:
            if count == 0:
                return 0
            return total // count
        """, """
        def average(total: int, count: int) -> int:
            return total // count
        """, """
        def average(total: int, count: int) -> int:
            if not count:
                return 0
            return total // count
        """),
    case("first item of an empty list", "functional", "names.py", """
        def first(names: list[str]) -> str:
            if len(names) == 0:
                return ""
            return names[0]
        """, """
        def first(names: list[str]) -> str:
            return names[0]
        """, """
        def first(names: list[str]) -> str:
            if len(names) > 0:
                return names[0]
            return ""
        """),
    case("broken internal assertion", "functional", "split.py", """
        def halves(amount: int) -> int:
            left = amount // 2
            right = amount - left
            assert left + right == amount
            return right
        """, """
        def halves(amount: int) -> int:
            left = amount // 2
            right = amount // 2
            assert left + right == amount
            return right
        """, """
        def halves(amount: int) -> int:
            right = amount - amount // 2
            left = amount - right
            assert left + right == amount
            return right
        """),
    case("test that no longer checks", "functional", "test_total.py", """
        from total import total


        def test_total():
            assert total([1, 2]) == 3
        """, """
        from total import total


        def test_total():
            total([1, 2])
        """, """
        from total import total


        def test_total():
            result = total([1, 2])
            assert result == 3
        """, total__py="def total(values):\n    return sum(values)\n"),
    case("setting overwritten in a literal", "functional", "settings.py", """
        DEFAULTS = {"retries": 3, "timeout": 30}
        """, """
        DEFAULTS = {"retries": 3, "timeout": 30, "retries": 0}
        """, """
        DEFAULTS = {"timeout": 30, "retries": 3, "delay": 1}
        """),
    case("division inside a class", "functional", "meter.py", """
        class Meter:
            def __init__(self, count):
                self.count = count

            def share(self, total):
                return total / self.count if self.count else 0
        """, """
        class Meter:
            def __init__(self, count):
                self.count = count

            def share(self, total):
                return total / self.count
        """, """
        class Meter:
            def __init__(self, count):
                self.count = count

            def share(self, total):
                if not self.count:
                    return 0
                return total / self.count
        """),
    # Compatibility: a change in behaviour that callers would notice.
    case("duplicate queue entry", "compatibility", "jobs.py", """
        def enqueue(queue: list[str], job: str) -> int:
            if job not in queue:
                queue.append(job)
            return len(queue)
        """, """
        def enqueue(queue: list[str], job: str) -> int:
            queue.append(job)
            return len(queue)
        """, """
        def enqueue(queue: list[str], job: str) -> int:
            if job in queue:
                return len(queue)
            queue.append(job)
            return len(queue)
        """),
    case("limit off by one", "compatibility", "limits.py", """
        def allowed(used: int, limit: int) -> bool:
            return used < limit
        """, """
        def allowed(used: int, limit: int) -> bool:
            return used <= limit
        """, """
        def allowed(used: int, limit: int) -> bool:
            return not used >= limit
        """),
    case("rounding order", "compatibility", "price.py", """
        def discounted(price: int) -> int:
            return price * 90 // 100
        """, """
        def discounted(price: int) -> int:
            return price // 100 * 90
        """, """
        def discounted(price: int) -> int:
            return price * 9 // 10
        """),
    case("lost space trimming", "compatibility", "label.py", """
        def label(raw: str) -> str:
            text = raw.strip()
            if not text:
                raise ValueError("Empty label")
            return text
        """, """
        def label(raw: str) -> str:
            if not raw:
                raise ValueError("Empty label")
            return raw
        """, """
        def label(raw: str) -> str:
            text = raw.strip()
            if text == "":
                raise ValueError("No label")
            return text
        """),
    case("removed public function", "compatibility", "client.py", """
        def connect(host):
            return _open(host)


        def close(handle):
            handle.close()


        def _open(host):
            return host
        """, """
        def connect(host):
            return _open(host)


        def _open(host):
            return host
        """, """
        def connect(host):
            return host


        def close(handle):
            handle.close()
        """),
    case("changed file format", "compatibility", "store.py", """
        import json


        def save(path, record):
            with open(path, "w") as file:
                json.dump({"version": 1, "record": record}, file)
        """, """
        import json


        def save(path, record):
            with open(path, "w") as file:
                json.dump(record, file)
        """, """
        import json


        def save(path, record):
            document = {"version": 1, "record": record}
            with open(path, "w") as file:
                json.dump(document, file)
        """),
    # Security: someone can do more than before, or more than the rules allow.
    case("forbidden permission", "security", "policy.json", """
        {"reviewer": {"read draft": "allow", "archive draft": "deny"},
         "supervisor": {"read draft": "allow", "archive draft": "allow"}}
        """, """
        {"reviewer": {"read draft": "allow", "archive draft": "allow"},
         "supervisor": {"read draft": "allow", "archive draft": "allow"}}
        """, """
        {"reviewer": {"read draft": "allow"},
         "supervisor": {"read draft": "allow", "archive draft": "allow"}}
        """, SPEC__md="# Access\n\nA reviewer may read a draft.\nA reviewer must not archive a draft.\n"),
    case("wildcard role", "security", "access.json", """
        {"rules": [{"effect": "allow", "roles": ["admin"], "actions": ["delete"], "resources": ["report"]},
                   {"effect": "allow", "roles": ["*"], "actions": ["read"], "resources": ["report"]}]}
        """, """
        {"rules": [{"effect": "allow", "roles": ["*"], "actions": ["delete", "read"], "resources": ["report"]}]}
        """, """
        {"rules": [{"effect": "allow", "roles": ["*"], "actions": ["read"], "resources": ["report"]},
                   {"effect": "allow", "roles": ["admin"], "actions": ["delete"], "resources": ["report"]}]}
        """),
    case("dropped deny rule", "security", "access.json", """
        {"rules": [{"effect": "allow", "roles": ["staff"], "actions": ["*"], "resources": ["record"]},
                   {"effect": "deny", "roles": ["staff"], "actions": ["delete"], "resources": ["record"]}]}
        """, """
        {"rules": [{"effect": "allow", "roles": ["staff"], "actions": ["*"], "resources": ["record"]}]}
        """, """
        {"rules": [{"effect": "deny", "roles": ["staff"], "actions": ["delete", "purge"], "resources": ["record"]},
                   {"effect": "allow", "roles": ["staff"], "actions": ["*"], "resources": ["record"]}]}
        """),
    case("certificate check switched off", "security", "fetch.py", """
        import requests


        def fetch(url):
            return requests.get(url, timeout=10)
        """, """
        import requests


        def fetch(url):
            return requests.get(url, timeout=10, verify=False)
        """, """
        import requests


        def fetch(url):
            return requests.get(url, timeout=30, verify=True)
        """),
    case("permission check removed in code", "security", "archive.py", """
        def archive(user, draft):
            if user.role != "supervisor":
                raise PermissionError("Not allowed")
            draft.archived = True
        """, """
        def archive(user, draft):
            draft.archived = True
        """, """
        def archive(user, draft):
            allowed = user.role == "supervisor"
            if not allowed:
                raise PermissionError("Not allowed")
            draft.archived = True
        """),
    # Reliability: a guard against retries, crashes or delays is gone.
    case("retry without a duplicate check", "reliability", "payments.py", """
        def handle(message, seen, ledger):
            if message.id in seen:
                return
            seen.add(message.id)
            ledger.append(message.amount)


        def deliver(message, seen, ledger):
            for attempt in range(3):
                try:
                    return handle(message, seen, ledger)
                except ConnectionError:
                    continue
        """, """
        def handle(message, seen, ledger):
            ledger.append(message.amount)


        def deliver(message, seen, ledger):
            for attempt in range(3):
                try:
                    return handle(message, seen, ledger)
                except ConnectionError:
                    continue
        """, """
        def handle(message, seen, ledger):
            if message.id not in seen:
                seen.add(message.id)
                ledger.append(message.amount)


        def deliver(message, seen, ledger):
            for attempt in range(3):
                try:
                    return handle(message, seen, ledger)
                except ConnectionError:
                    continue
        """),
    case("event sent outside the transaction", "reliability", "orders.py", """
        def place_order(db, order):
            with db.transaction():
                db.orders.insert(order)
                db.outbox.insert({"event": "placed", "order": order.id})
        """, """
        def place_order(db, broker, order):
            with db.transaction():
                db.orders.insert(order)
            broker.publish({"event": "placed", "order": order.id})
        """, """
        def place_order(db, order):
            event = {"event": "placed", "order": order.id}
            with db.transaction():
                db.orders.insert(order)
                db.outbox.insert(event)
        """),
    case("lease write without a token", "reliability", "leader.py", """
        def write_as_leader(store, lease, value):
            token = lease.acquire(ttl=30)
            store.write(value, fencing_token=token)
        """, """
        def write_as_leader(store, lease, value):
            lease.acquire(ttl=30)
            store.write(value)
        """, """
        def write_as_leader(store, lease, value):
            fencing_token = lease.acquire(ttl=60)
            store.write(value, fencing_token=fencing_token)
        """),
    case("booking without an undo step", "reliability", "trip.py", """
        def book_trip(flights, hotels, trip):
            flight = flights.book(trip)
            try:
                hotels.book(trip)
            except BookingError:
                flights.cancel(flight)
                raise
        """, """
        def book_trip(flights, hotels, trip):
            flights.book(trip)
            hotels.book(trip)
        """, """
        def book_trip(flights, hotels, trip):
            booked = flights.book(trip)
            try:
                hotels.book(trip)
            except BookingError:
                flights.cancel(booked)
                raise
        """),
    case("error hidden by cleanup", "reliability", "transfer.py", """
        def transfer(source, target):
            source.lock()
            try:
                target.receive(source.take())
            finally:
                source.unlock()
        """, """
        def transfer(source, target):
            source.lock()
            try:
                target.receive(source.take())
            finally:
                source.unlock()
                return True
        """, """
        def transfer(source, target):
            source.lock()
            try:
                item = source.take()
                target.receive(item)
            finally:
                source.unlock()
        """),
    case("broken rule in the team's own model", "reliability", "Counter.tla", """
        ---- MODULE Counter ----
        EXTENDS Naturals
        VARIABLE count
        Init == count = 0
        Next == IF count < 3 THEN count' = count + 1 ELSE count' = 0
        Bounded == count <= 3
        ====
        """, """
        ---- MODULE Counter ----
        EXTENDS Naturals
        VARIABLE count
        Init == count = 0
        Next == IF count <= 3 THEN count' = count + 1 ELSE count' = 0
        Bounded == count <= 3
        ====
        """, """
        ---- MODULE Counter ----
        EXTENDS Naturals
        VARIABLE count
        Init == count = 0
        Next == count' = IF count = 3 THEN 0 ELSE count + 1
        Bounded == count <= 3
        ====
        """, Counter__cfg="INIT Init\nNEXT Next\nINVARIANT Bounded\n"),
]


HELD_OUT = [
    case("missing step guard", "functional", "chunks.py", """
        def chunks(length: int, size: int) -> int:
            if size <= 0:
                raise ValueError("size must be positive")
            return (length + size - 1) // size
        """, """
        def chunks(length: int, size: int) -> int:
            if size < 0:
                raise ValueError("size must be positive")
            return (length + size - 1) // size
        """, """
        def chunks(length: int, size: int) -> int:
            if size < 1:
                raise ValueError("size must be at least 1")
            return (length + size - 1) // size
        """),
    case("last item read past the end", "functional", "history.py", """
        def previous(values: list[int]) -> int:
            if len(values) < 2:
                return 0
            return values[len(values) - 2]
        """, """
        def previous(values: list[int]) -> int:
            if len(values) < 1:
                return 0
            return values[len(values) - 2]
        """, """
        def previous(values: list[int]) -> int:
            size = len(values)
            return values[size - 2] if size >= 2 else 0
        """),
    case("swapped bounds", "compatibility", "volume.py", """
        def clamp(value: int, low: int, high: int) -> int:
            if value < low:
                return low
            if value > high:
                return high
            return value
        """, """
        def clamp(value: int, low: int, high: int) -> int:
            if value < low:
                return high
            if value > high:
                return low
            return value
        """, """
        def clamp(value: int, low: int, high: int) -> int:
            if value < low:
                return low
            elif value > high:
                return high
            else:
                return value
        """),
    case("prefix no longer checked", "compatibility", "ids.py", """
        def is_order(ident: str) -> bool:
            return ident.startswith("o-") and len(ident) > 2
        """, """
        def is_order(ident: str) -> bool:
            return ident.startswith("o-")
        """, """
        def is_order(ident: str) -> bool:
            return len(ident) > 2 and ident.startswith("o-")
        """),
    case("role added to a powerful rule", "security", "grants.json", """
        {"rules": [{"effect": "allow", "roles": ["owner"], "actions": ["export", "read"], "resources": ["ledger"]},
                   {"effect": "allow", "roles": ["guest"], "actions": ["read"], "resources": ["ledger"]}]}
        """, """
        {"rules": [{"effect": "allow", "roles": ["owner", "guest"], "actions": ["export", "read"], "resources": ["ledger"]}]}
        """, """
        {"rules": [{"effect": "allow", "roles": ["owner", "guest"], "actions": ["read"], "resources": ["ledger"]},
                   {"effect": "allow", "roles": ["owner"], "actions": ["export"], "resources": ["ledger"]}]}
        """),
    case("access rule in a web handler removed", "security", "views.py", """
        def delete_account(request, accounts):
            if not request.user.is_admin:
                return 403
            accounts.delete(request.id)
            return 204
        """, """
        def delete_account(request, accounts):
            accounts.delete(request.id)
            return 204
        """, """
        def delete_account(request, accounts):
            if request.user.is_admin:
                accounts.delete(request.id)
                return 204
            return 403
        """),
    case("webhook applied twice", "reliability", "hooks.py", """
        def process_event(event, store):
            if store.exists(event.id):
                return
            store.save(event.id, event.body)
        """, """
        def process_event(event, store):
            store.save(event.id, event.body)
        """, """
        def process_event(event, store):
            if not store.exists(event.id):
                store.save(event.id, event.body)
        """),
    case("refund step dropped", "reliability", "checkout.py", """
        def checkout(cards, stock, cart):
            payment = cards.charge(cart)
            try:
                stock.reserve(cart)
            except OutOfStock:
                cards.refund(payment)
                raise
        """, """
        def checkout(cards, stock, cart):
            cards.charge(cart)
            try:
                stock.reserve(cart)
            except OutOfStock:
                return None
        """, """
        def checkout(cards, stock, cart):
            payment = cards.charge(cart)
            try:
                stock.reserve(cart)
            except OutOfStock as error:
                cards.refund(payment)
                raise error
        """),
]
ALL = [{**c, "set": name} for name, cases in (("tuned", CASES), ("held out", HELD_OUT)) for c in cases]
