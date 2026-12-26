"""An optional list of companies or people to start from. Cells are data, never instructions."""
import csv
from pathlib import Path
import re

EMAIL = re.compile(r"[^\s@,;<>]+@[^\s@,;<>]+\.[^\s@,;<>]+")
DOMAIN = re.compile(r"[a-z0-9-]+(?:\.[a-z0-9-]+)+")
HEADINGS = {
    "domain": ("domain", "website", "company domain", "company website", "url"),
    "company": ("company", "company name", "account", "organization"),
    "first_name": ("first name", "firstname", "first"),
    "last_name": ("last name", "lastname", "last"),
    "name": ("name", "full name", "contact"),
    "title": ("title", "job title", "role"),
    "email": ("email", "work email", "email address"),
}


def clean_domain(value):
    host = re.sub(r"^[a-z]+://", "", value.strip().casefold()).split("/")[0].split(":")[0].removeprefix("www.")
    return host if DOMAIN.fullmatch(host) else ""


def domains(text):
    """Domains typed into a setup field, separated by commas, spaces or lines."""
    found = [clean_domain(part) for part in re.split(r"[\s,;]+", text or "") if part]
    return list(dict.fromkeys(d for d in found if d))


def read_leads(path):
    """Return one row per usable line, and the line numbers without a company domain."""
    path = Path(path).expanduser()
    if path.stat().st_size > 10_000_000:
        raise ValueError("The leads file is larger than 10 MB")
    rows, unusable = [], []
    with path.open(newline="", encoding="utf-8-sig") as handle:
        reader = csv.DictReader(handle)
        headings = {(name or "").strip().casefold().replace("_", " "): name for name in reader.fieldnames or []}
        columns = {field: next((headings[n] for n in names if n in headings), None)
                   for field, names in HEADINGS.items()}
        if not columns["domain"] and not columns["email"]:
            raise ValueError("The leads file needs a domain, website or email column")
        for line, raw in enumerate(reader, 2):
            if line > 10_001:
                raise ValueError("The leads file has more than 10,000 rows")
            row = {field: (raw.get(name) or "").strip()[:300] if name else "" for field, name in columns.items()}
            email = row["email"].casefold()
            row["email"] = email if EMAIL.fullmatch(email) else ""
            row["domain"] = clean_domain(row["domain"] or row["email"].rpartition("@")[2])
            if not row["first_name"] and row["name"]:
                row["first_name"], _, row["last_name"] = row["name"].partition(" ")
            if row["domain"]:
                rows.append(row)
            else:
                unusable.append(line)
    return rows, unusable
