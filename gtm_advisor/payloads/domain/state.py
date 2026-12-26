"""The local GTM database: accounts, people, messages, vendor answers and spend."""
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import sqlite3
import time


def digest(value):
    text = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(text.encode()).hexdigest()


class State:
    def __init__(self, root):
        folder = Path(root) / "state" / "gtm"
        folder.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.path = folder / "gtm.sqlite3"
        with self.connection() as db:
            db.executescript("""
                CREATE TABLE IF NOT EXISTS records(kind TEXT, id TEXT, body TEXT NOT NULL, PRIMARY KEY(kind, id));
                CREATE TABLE IF NOT EXISTS attempts(id TEXT PRIMARY KEY, state TEXT NOT NULL, body TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS answers(id TEXT PRIMARY KEY, at REAL NOT NULL, body TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS spend(at REAL NOT NULL, tool TEXT NOT NULL, status TEXT NOT NULL, usd REAL NOT NULL);
            """)
        self.path.chmod(0o600)

    @contextmanager
    def connection(self):
        db = sqlite3.connect(self.path, timeout=15)
        try:
            db.execute("PRAGMA synchronous=FULL")
            with db:
                yield db
        finally:
            db.close()

    def get(self, kind, key, default=None):
        with self.connection() as db:
            row = db.execute("SELECT body FROM records WHERE kind=? AND id=?", (kind, key)).fetchone()
        return json.loads(row[0]) if row else default

    def put(self, kind, key, body):
        with self.connection() as db:
            db.execute("INSERT INTO records VALUES(?,?,?) ON CONFLICT(kind,id) DO UPDATE SET body=excluded.body",
                       (kind, key, json.dumps(body)))

    def items(self, kind):
        """Records in the order they were first saved."""
        with self.connection() as db:
            rows = db.execute("SELECT id, body FROM records WHERE kind=? ORDER BY rowid", (kind,)).fetchall()
        return [(key, json.loads(body)) for key, body in rows]

    # One transaction claims each external effect, so a restart cannot repeat it.
    def claim(self, key, body):
        with self.connection() as db:
            cursor = db.execute("INSERT OR IGNORE INTO attempts VALUES(?,?,?)", (key, "sending", json.dumps(body)))
            return cursor.rowcount == 1

    def receipt(self, key, status, body):
        with self.connection() as db:
            db.execute("UPDATE attempts SET state=?, body=? WHERE id=?", (status, json.dumps(body), key))

    def attempt(self, key):
        with self.connection() as db:
            row = db.execute("SELECT state, body FROM attempts WHERE id=?", (key,)).fetchone()
        return {**json.loads(row[1]), "status": row[0]} if row else None

    def suppress(self, email, reason):
        self.put("suppression", email.strip().casefold(), {"reason": reason})

    def suppressed(self, email):
        return self.get("suppression", email.strip().casefold()) is not None

    def save_answer(self, key, tool, answer):
        """Record a vendor answer with its cost. A failed call is charged but never reused."""
        now = time.time()
        with self.connection() as db:
            if answer["status"] != "error":
                db.execute("INSERT OR REPLACE INTO answers VALUES(?,?,?)", (key, now, json.dumps(answer)))
            db.execute("INSERT INTO spend VALUES(?,?,?,?)", (now, tool, answer["status"], answer["cost_usd"]))

    def saved_answer(self, key, max_age_seconds):
        with self.connection() as db:
            row = db.execute("SELECT body FROM answers WHERE id=? AND at>=?",
                             (key, time.time() - max_age_seconds)).fetchone()
        return json.loads(row[0]) if row else None

    def spent_this_month(self):
        start = datetime.now(timezone.utc).replace(day=1, hour=0, minute=0, second=0, microsecond=0)
        with self.connection() as db:
            return db.execute("SELECT COALESCE(SUM(usd), 0) FROM spend WHERE at>=?", (start.timestamp(),)).fetchone()[0]

    def spend_by_tool(self):
        with self.connection() as db:
            return db.execute("SELECT tool, COUNT(*), SUM(status='ok'), SUM(usd) FROM spend "
                              "GROUP BY tool ORDER BY SUM(usd) DESC, tool").fetchall()
