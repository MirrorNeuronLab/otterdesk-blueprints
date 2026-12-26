"""Tables for a spreadsheet, a sequencer or another agent."""
import csv
import io


def _safe(value):
    """A cell that starts like a formula is stored as text."""
    text = "" if value is None else str(value)
    return "'" + text if text[:1] in ("=", "+", "-", "@", "\t", "\r") else text


def table(columns, rows):
    output = io.StringIO()
    writer = csv.writer(output, lineterminator="\n")
    writer.writerow(columns)
    writer.writerows([_safe(cell) for cell in row] for row in rows)
    return output.getvalue()


def accounts_csv(rows):
    return table(
        ["company", "domain", "industry", "country", "employees", "funding_stage", "status", "fit", "score", "reason",
         "sources", "latest_signal", "signal_date"],
        [[a["company"]["name"], a["domain"], a["company"].get("industry"), a["company"].get("country"),
          a["company"].get("employees"), a["company"].get("funding_stage"), a["status"], a.get("fit"), a.get("score"),
          a.get("reason"), " ".join(c["source"] for c in a.get("cited", [])),
          *((a["signals"][0]["summary"], a["signals"][0]["date"]) if a.get("signals") else ("", ""))] for a in rows])


def contacts_csv(rows, suppressed):
    return table(
        ["first_name", "last_name", "title", "company", "email", "email_status", "phone", "status", "reply",
         "do_not_contact", "email_lookups"],
        [[c["first_name"], c["last_name"], c["title"], c["company"], c["email"], c["email_status"], c["phone"], c["status"],
          c.get("reply", ""), "yes" if c["email"] and suppressed(c["email"]) else "no",
          "; ".join(f"{t['provider']}: {t['result']}" for t in c["email_trail"])] for c in rows])
