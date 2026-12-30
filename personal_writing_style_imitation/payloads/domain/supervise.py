"""Run a command that ends when the process that started it ends.

The parent keeps this script's standard input open and never writes to it. The
input closes however the parent stops, including after SIGKILL. The command
and everything it started are then killed.
"""

import os
import signal
import subprocess
import sys
import threading


def stop_group(process):
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        # The group has already ended. macOS reports that as a missing permission.
        pass


def main(command):
    process = subprocess.Popen(
        command, stdin=subprocess.DEVNULL, start_new_session=True
    )

    def stop_with_parent():
        os.read(0, 1)
        stop_group(process)

    threading.Thread(target=stop_with_parent, daemon=True).start()
    code = process.wait()
    stop_group(process)
    return code if code >= 0 else 128 - code


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
