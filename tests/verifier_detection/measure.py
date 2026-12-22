"""Count the seeded defects that each specialist finds, and its alarms on harmless changes.

    python tests/verifier_detection/measure.py --output software_verifier_suite/benchmarks

This starts the real checkers with Podman. The rule review needs a live model and is not measured.
"""
import argparse
from concurrent.futures import ProcessPoolExecutor
import json
import multiprocessing
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

TESTS = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(TESTS), str(TESTS.parent)]
import conftest  # noqa: E402,F401  Puts the sibling checkouts on the import path.
import formal_checkers  # noqa: E402
import wit_workflow_fixture  # noqa: E402
from verifier_detection.cases import ALL  # noqa: E402

ROLES = ("functional", "compatibility", "security", "reliability")
LABELS = {"code_check": "every input", "code_comparison": "old and new behaviour", "policy_proof": "access policy",
          "design_model": "design model"}


def outcome(report):
    """What a reader learns about this change: a deciding failure, a suggestion, an open question or nothing."""
    new_findings = {i for f in report["findings"] if f.get("change") != "Already in the baseline" for i in f["check_ids"]}
    new = [c for c in report["checks"] if c["status"] == "failed" and c["id"] in new_findings]
    found = [c for c in new if not c["advisory"]] or new
    formal = {c["id"]: c.get("method") for c in report["plan"]["checks"]}
    how = sorted({LABELS.get(formal[c["id"]], c["kind"].replace("_", " ")) for c in found})
    if found:
        return ("suggestion" if found[0]["advisory"] else "failed"), how
    open_checks = [c for c in report["checks"] if c["status"] in ("inconclusive", "blocked") and c["kind"] == "formal_check"]
    if open_checks:
        return "open", sorted({LABELS[formal[c["id"]]] for c in open_checks})
    return ("not covered", []) if report["plan"]["formal_gaps"] else ("nothing", [])


def run(job):
    from block_workflow_fixture import run_sample
    from test_verifier_rules import comparison
    index, kind = job
    case = ALL[index]
    wit_workflow_fixture.FORMAL = formal_checkers.answer
    with TemporaryDirectory(prefix="mn-detection-") as folder:
        pair = comparison(Path(folder) / "pair", case["base"], {**case["base"], **case[kind]})
        values = {"input_folder": str(pair)}
        result = run_sample(f"{case['role']}_verifier", inputs=values, config={"inputs": {"payload": values}},
                            runs_root=Path(folder) / "runs", wasmtime_timeout=300)
        return outcome(result["final_artifact"])


WORDS = {"failed": "Found, fails the review", "suggestion": "Found, as a suggestion", "open": "Asks a question",
         "not covered": "Listed as not covered", "nothing": "Nothing reported"}
FOUND = ("failed", "suggestion")


def page(rows):
    """The results as a document. Misses are shown beside the finds."""
    cell = lambda r: WORDS[r["result"]] + (f" ({', '.join(r['by'])})" if r["by"] else "")
    count = lambda kind, some: f"{sum(r[kind]['result'] in FOUND for r in some)} of {len(some)}"
    lines = ["# Seeded defects found", "", "Each case is a small change with one known defect, beside a harmless change to the same code. "
             "Each change goes to one specialist, with no scope or setup. The checkers are the real ones.", "",
             "| Cases | Defects found | False alarms on harmless changes |", "| --- | --- | --- |"]
    for name, label in (("tuned", "Used while improving the checks"), ("held out", "Written afterwards, never tuned on")):
        some = [r for r in rows if r["set"] == name]
        lines.append(f"| {label} | {count('defect', some)} | {count('clean', some)} |")
    asked = sum(r["clean"]["result"] == "open" for r in rows)
    lines += ["", f"On {asked} of the {len(rows)} harmless changes, a design check asked a question that code reading can't answer. "
              "That is not counted as an alarm.", "", "The cases are few, short and written by the same author as the checks. They show what each method can and can't see. "
              "They don't predict a detection rate for your project.", "",
              "The rule review is not measured here, because it needs a live model.", ""]
    for role in ROLES:
        lines += [f"## {role.capitalize()}", "", "| Case | Defective change | Harmless change |", "| --- | --- | --- |"]
        lines += [f"| {r['case']}{' (held out)' if r['set'] == 'held out' else ''} | {cell(r['defect'])} | {cell(r['clean'])} |"
                  for r in rows if r["specialist"] == role]
        lines.append("")
    lines += ["## What the misses show", "", (Path(__file__).parent / "misses.md").read_text().strip(), "", "## Run it again", "",
              "This builds and starts the real checkers with Podman. Z3 must be installed in the Python environment.", "",
              "```sh", "python tests/verifier_detection/measure.py --output software_verifier_suite/benchmarks", "```", "",
              "[Raw results](detection-results.json) · [Cases](../../tests/verifier_detection/cases.py)", ""]
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    jobs = [(i, kind) for i in range(len(ALL)) for kind in ("defect", "clean")]
    with formal_checkers.running(), ProcessPoolExecutor(args.jobs, multiprocessing.get_context("spawn")) as pool:
        results = dict(zip(jobs, pool.map(run, jobs)))
    rows = [{"set": c["set"], "case": c["name"], "specialist": c["role"], **{k: dict(zip(("result", "by"), results[i, k])) for k in ("defect", "clean")}}
            for i, c in enumerate(ALL)]
    (args.output / "detection-results.json").write_text(json.dumps(rows, indent=2) + "\n")
    (args.output / "DETECTION.md").write_text(page(rows))
    for row in rows:
        print(row["set"], "|", row["specialist"], "|", row["case"], "|", row["defect"], "|", row["clean"])


if __name__ == "__main__":
    main()
