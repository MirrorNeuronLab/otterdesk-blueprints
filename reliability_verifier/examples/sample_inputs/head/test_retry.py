import pytest

from retry import LONGEST_WAIT, call_with_retry


class Flaky:
    """Fail a set number of times, then succeed."""

    def __init__(self, failures):
        self.failures, self.calls = failures, 0

    def __call__(self):
        self.calls += 1
        if self.calls <= self.failures:
            raise ConnectionError("not ready")
        return "done"


def test_recovers_after_two_failures():
    service, waits = Flaky(2), []
    assert call_with_retry(service, 3, waits.append) == "done"
    assert (service.calls, waits) == (3, [1, 2])


def test_reports_the_failure_when_attempts_run_out():
    service = Flaky(5)
    with pytest.raises(ConnectionError):
        call_with_retry(service, 3, lambda seconds: None)
    assert service.calls == 3


def test_waits_never_exceed_the_limit():
    waits = []
    assert call_with_retry(Flaky(7), 8, waits.append) == "done"
    assert max(waits) == LONGEST_WAIT
