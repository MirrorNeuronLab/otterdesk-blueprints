import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

from payloads.domain.training import _run_supervised


ROOT = Path(__file__).resolve().parents[1]
# Stands in for Axolotl: it starts its own worker, and both would run for a minute.
TRAINING = """
import os, subprocess, sys, time
from pathlib import Path
worker = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
pids = Path(sys.argv[1])
pids.with_suffix(".tmp").write_text(f"{os.getpid()} {worker.pid}")
pids.with_suffix(".tmp").rename(pids)
time.sleep(60)
"""
LEARNER = """
import os, signal, sys
from payloads.domain.training import _run_supervised
# A test run in the background inherits an ignored SIGINT.
signal.signal(signal.SIGINT, signal.default_int_handler)
_run_supervised(sys.argv[1:], env=os.environ, cwd=".", log=sys.stderr, timeout=60)
"""


def wait_for(condition, seconds=10):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if condition():
            return True
        time.sleep(0.02)
    return False


def running(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


class TrainingProcessTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.pids = Path(temp.name) / "pids"
        self.training = [sys.executable, "-c", TRAINING, str(self.pids)]

    def started(self):
        self.assertTrue(wait_for(self.pids.exists), "The training did not start.")
        pids = [int(pid) for pid in self.pids.read_text().split()]
        for pid in pids:
            self.addCleanup(lambda pid=pid: running(pid) and os.kill(pid, 9))
        return pids

    def assert_stopped(self, pids):
        self.assertTrue(
            wait_for(lambda: not any(map(running, pids))),
            "The training is still running.",
        )

    def run_supervised(self, command, timeout=30):
        with open(os.devnull, "w") as log:
            _run_supervised(command, env=os.environ, cwd=".", log=log, timeout=timeout)

    def test_training_stops_however_the_learner_is_stopped(self):
        for number in (signal.SIGTERM, signal.SIGKILL, signal.SIGHUP, signal.SIGINT):
            with self.subTest(signal=number.name):
                self.pids.unlink(missing_ok=True)
                learner = subprocess.Popen(
                    [sys.executable, "-c", LEARNER, *self.training],
                    cwd=ROOT,
                    stderr=subprocess.DEVNULL,
                )
                self.addCleanup(learner.kill)
                pids = self.started()
                self.assertTrue(all(map(running, pids)))
                learner.send_signal(number)
                learner.wait(timeout=10)
                self.assert_stopped(pids)

    def test_training_stops_at_the_time_limit(self):
        with self.assertRaises(subprocess.TimeoutExpired):
            self.run_supervised(self.training, timeout=2)
        self.assert_stopped(self.started())

    def test_the_training_result_is_passed_on(self):
        self.run_supervised([sys.executable, "-c", "pass"])
        for code, expected in (("raise SystemExit(3)", 3), ("import os; os.abort()", 134)):
            with self.assertRaises(subprocess.CalledProcessError) as raised:
                self.run_supervised([sys.executable, "-c", code])
            self.assertEqual(raised.exception.returncode, expected)


if __name__ == "__main__":
    unittest.main()
