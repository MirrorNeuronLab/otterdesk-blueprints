"""Repeat an operation that may fail for a short time."""


def call_with_retry(operation, attempts, wait):
    for attempt in range(attempts):
        try:
            return operation()
        except ConnectionError:
            if attempt == attempts - 1:
                raise
            wait(2 ** attempt)
