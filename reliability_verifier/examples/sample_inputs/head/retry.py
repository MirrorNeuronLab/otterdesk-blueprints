"""Repeat an operation that may fail for a short time."""


LONGEST_WAIT = 30


def call_with_retry(operation, attempts, wait):
    for attempt in range(attempts):
        try:
            return operation()
        except ConnectionError:
            if attempt == attempts - 1:
                raise
            wait(min(2 ** attempt, LONGEST_WAIT))
