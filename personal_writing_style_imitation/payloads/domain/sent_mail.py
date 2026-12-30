"""Collect the author's sent mail from the Mail app through Computer Use.

Computer Use only operates Mail: it saves the Sent mailbox to one file. The code
here decides what is kept, so received mail is dropped whatever was selected.
"""

import argparse
import json
import mailbox
import os
import secrets
import shutil
import subprocess
import sys
import tempfile
import time
from email.message import EmailMessage
from pathlib import Path

from mn_email_archive_skill import authored_messages

from .folder import author_addresses
from .passages import digest


COMPUTER_USE = "general_computer_use"
MAIL_APP = "com.apple.mail"
COLLECTION = "Sent Mail.mbox"
# Computer Use may take one hour, plus its setup and publication steps.
RUN_SECONDS = 4800

# Return can press a button and needs approval, so the steps avoid it. "Do not
# send" withdraws the approval that the word "mail" could otherwise imply.
TASK = """Save a copy of my Sent mailbox from the Mail app to one file in the Downloads folder.
Do not send, reply to, forward or write any message. Do not delete, move, flag or change any message. Do not open links or attachments.
Work in the main Mail window, one step at a time:
1. In the sidebar, select the mailbox named Sent. If the sidebar is hidden, press cmd+ctrl+s. If there are several Sent mailboxes, select the one that combines all accounts. Never use Inbox, All Mail, Drafts or another mailbox. If you find no Sent mailbox, ask me.
2. Click the first row of the message list, then press cmd+a to select every row.
3. Press cmd+shift+s. A Save panel opens.
4. In the Format pop-up button, choose Raw Message Source.
5. Put the cursor in the Save As field, press cmd+a, then type this name: {name}
6. Press cmd+alt+l to choose the Downloads folder. Check that the panel shows Downloads.
7. Activate the Save button once. Wait until the Save panel is closed.
The task is finished when the Save panel is closed and Mail shows the Sent mailbox. Do not save a second time."""


def ask_computer_use(name, target=COMPUTER_USE):
    """Run Computer Use on Mail only, and follow it to the end."""
    mn = shutil.which("mn")
    if mn is None:
        raise RuntimeError("Install the mn command on this Mac to use Computer Use.")
    result = subprocess.run(
        [
            mn,
            "blueprint",
            "run",
            target,
            "--set",
            "inputs.payload.task=" + TASK.format(name=name),
            "--set",
            "inputs.payload.target_app_bundle_id=" + MAIL_APP,
            "--follow-seconds",
            str(RUN_SECONDS),
        ]
    )
    if result.returncode:
        raise RuntimeError(
            "Computer Use did not finish. Check its run and Mail before trying again. "
            f"If Downloads already has {name}, pass it with --export."
        )


def mailbox_file(export):
    """Return the mailbox inside Mail's export, which is a folder or a file."""
    path = export / "mbox" if export.is_dir() else export
    if path.is_file():
        with path.open("rb") as stream:
            if stream.read(5) == b"From ":
                return path
    raise ValueError(
        f"{export} is not a mailbox. Select all sent messages in Mail and save them "
        "as Raw Message Source, or use Mailbox > Export…"
    )


def saved_export(downloads, name, *, wait_seconds=300, pause=10):
    """Return the export once Mail, which saves in the background, is done with it."""
    waited, earlier = 0, None
    while True:
        exports = [path for path in downloads.iterdir() if name in path.name]
        if len(exports) > 1:
            raise RuntimeError(f"Mail saved more than one {name} in {downloads}.")
        size = None
        if exports:
            inner = exports[0] / "mbox"
            size = (inner if inner.exists() else exports[0]).stat().st_size
            if size == earlier:
                return exports[0]
        if size is None and waited >= wait_seconds:
            raise RuntimeError(
                f"Mail saved no {name} in {downloads}. "
                "Check the result of the Computer Use run."
            )
        earlier = size
        time.sleep(pause)
        waited += pause


def header(value):
    """Mail is untrusted: keep a header on one line and encodable."""
    return " ".join(value.encode("utf-8", "replace").decode("utf-8").split())


def own_words(mail):
    """Rebuild a message from the author's own text.

    Recipients, attachments and quoted mail are left out.
    """
    message = EmailMessage()
    message["From"] = mail.sender
    message["Subject"] = header(mail.subject)
    message["Message-ID"] = (
        header(mail.message_id) or f"<{digest(mail.subject + mail.text)}@sent-mail>"
    )
    if mail.references:
        message["References"] = " ".join(map(header, mail.references))
    # Base64 keeps lines that start with "From " intact in an mbox.
    message.set_content(
        mail.text.encode("utf-8", "replace").decode("utf-8"), cte="base64"
    )
    return message


def keep_sent(export, folder, authors):
    """Add new messages that the author sent to the collection in `folder`."""
    source = mailbox_file(export)
    collection = folder / COLLECTION
    with tempfile.TemporaryDirectory(prefix=".sent-mail-", dir=folder) as scratch:
        staged = Path(scratch, "mbox")
        staged.touch(mode=0o600)
        if collection.exists():
            shutil.copyfile(collection, staged)
        box = mailbox.mbox(staged)
        try:
            known = {header(str(message["Message-ID"])) for message in box}
            before, sent = len(known), 0
            for mail in authored_messages(source, authors):
                message = own_words(mail)
                identity = header(str(message["Message-ID"]))
                sent += 1
                if identity not in known:
                    known.add(identity)
                    box.add(message)
            if not sent:
                raise ValueError(
                    f"{export} has no mail sent from {', '.join(authors)}. "
                    "Check the addresses given with --author."
                )
            box.flush()
        finally:
            box.close()
        if len(known) > before:
            os.replace(staged, collection)
    return {
        "collection": str(collection),
        "sent_messages_read": sent,
        "added": len(known) - before,
        "collected": len(known),
    }


def collect(folder, authors, *, export=None, target=COMPUTER_USE, downloads=None):
    authors = author_addresses(authors)
    folder = Path(folder).expanduser().resolve(strict=True)
    if not folder.is_dir():
        raise ValueError("Choose the folder that holds the author's writing.")
    if export is not None:
        return keep_sent(Path(export).expanduser().resolve(strict=True), folder, authors)
    if sys.platform != "darwin":
        raise RuntimeError("Collect sent mail on the Mac where you use the Mail app.")
    downloads = downloads or Path.home() / "Downloads"
    # Only a file with this unique name is read and removed.
    name = f"sent-mail-{secrets.token_hex(4)}"
    print(
        "Computer Use will operate Mail now. Answer its questions in the run's Chat.",
        file=sys.stderr,
        flush=True,
    )
    ask_computer_use(name, target)
    saved = saved_export(downloads, name)
    result = keep_sent(saved, folder, authors)
    # The full export also holds recipients, attachments and quoted mail.
    if saved.is_dir():
        shutil.rmtree(saved)
    else:
        saved.unlink()
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--folder", required=True, type=Path, help="Folder that `learn` reads"
    )
    parser.add_argument(
        "--author",
        required=True,
        action="append",
        help="Your sending address; repeat for aliases",
    )
    parser.add_argument(
        "--export",
        type=Path,
        help="Use a mailbox you exported from Mail yourself, without Computer Use",
    )
    parser.add_argument(
        "--computer-use",
        default=COMPUTER_USE,
        help="Catalog ID or local folder of the Computer Use blueprint",
    )
    args = parser.parse_args(argv)
    try:
        result = collect(
            args.folder, args.author, export=args.export, target=args.computer_use
        )
    except (ValueError, OSError, RuntimeError) as exc:
        print(f"Sent mail: {exc}", file=sys.stderr)
        return 1
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0
