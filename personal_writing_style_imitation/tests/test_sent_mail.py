import contextlib
import io
import json
import mailbox
import tempfile
import unittest
from email.message import EmailMessage
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from payloads.domain import sent_mail
from payloads.domain.folder import file_samples


ME = "me@example.com"


def mail(number, sender=ME, body=None, **headers):
    message = EmailMessage()
    message["From"] = f"Someone <{sender}>"
    message["To"] = "private-recipient@example.net"
    message["Subject"] = headers.get("subject", f"Topic {number}")
    message["Message-ID"] = headers.get("message_id", f"<{number}@example.com>")
    message.set_content(body or f"My own words in message {number}.")
    return message


class SentMailTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.folder = self.root / "writing"
        self.downloads = self.root / "Downloads"
        self.folder.mkdir()
        self.downloads.mkdir()

    def export(self, *messages, name="export", package=True):
        """Mail saves several raw messages as a package that holds an mbox."""
        path = self.downloads / f"{name}.mbox"
        if package:
            path.mkdir()
            (path / "table_of_contents").write_bytes(b"\0")
        box = mailbox.mbox(path / "mbox" if package else path)
        for message in messages:
            box.add(message)
        box.close()
        return path

    def collection(self):
        return self.folder / sent_mail.COLLECTION

    def learned(self):
        """What the learner reads from the collection on the GPU host."""
        path = self.collection()
        return [row.text for row in file_samples(path, Path(path.name), [ME], "email")]

    def test_only_sent_messages_are_kept(self):
        received = mail(2, "other@example.org", "Words of somebody else.")
        shared = mail(3, body="Words with an unclear author.")
        shared.replace_header("From", f"{ME}, other@example.org")
        export = self.export(mail(1), received, shared)
        result = sent_mail.collect(self.folder, [ME.upper()], export=export)
        self.assertEqual((result["sent_messages_read"], result["added"]), (1, 1))
        self.assertEqual(self.learned(), ["My own words in message 1."])
        self.assertNotIn(b"other@example.org", self.collection().read_bytes())
        self.assertTrue(export.exists(), "An export made by the user stays")

    def test_recipients_attachments_and_quotes_are_left_out(self):
        reply = mail(1, body="I agree.\n\nOn Monday, Ana wrote:\n> A private quote.")
        reply.add_attachment(b"secret file", maintype="application", subtype="pdf",
                             filename="contract.pdf")
        sent_mail.collect(self.folder, [ME], export=self.export(reply))
        with contextlib.closing(mailbox.mbox(self.collection())) as box:
            stored = str(box[0])
        self.assertEqual(self.learned(), ["I agree."])
        for private in ("private-recipient", "contract.pdf", "Ana"):
            self.assertNotIn(private, stored)
        self.assertEqual(self.collection().stat().st_mode & 0o077, 0)

    def test_text_survives_the_collection_unchanged(self):
        text = "From here on, I write naïvely — 你好 👋.\n\n  Indented line.\n\nBye"
        # The skill drops ">From" lines, so the export itself holds base64.
        message = mail(1, subject="Résumé 你好 " + "long " * 40)
        message.set_content(text, cte="base64")
        sent_mail.collect(self.folder, [ME], export=self.export(message, package=False))
        self.assertEqual(self.learned(), [text])

    def test_a_later_export_adds_only_new_messages(self):
        no_id = mail(9)
        del no_id["Message-ID"]
        long_id = mail(8, message_id=f"<{'x' * 300}@example.com>")
        first = self.export(mail(1), no_id, long_id, name="first")
        sent_mail.collect(self.folder, [ME], export=first)
        before = self.collection().stat()
        again = sent_mail.collect(self.folder, [ME], export=first)
        self.assertEqual((again["added"], again["collected"]), (0, 3))
        self.assertEqual(self.collection().stat().st_mtime_ns, before.st_mtime_ns)
        # A partial export must not remove what was collected earlier.
        later = sent_mail.collect(
            self.folder, [ME], export=self.export(mail(2), name="later")
        )
        self.assertEqual((later["added"], later["collected"]), (1, 4))
        self.assertEqual(len(self.learned()), 4)
        self.assertEqual([path.name for path in self.folder.iterdir()], ["Sent Mail.mbox"])

    def test_a_wrong_export_changes_nothing(self):
        single = self.downloads / "one.eml"
        single.write_bytes(bytes(mail(1)))
        received = self.export(mail(2, "other@example.org"), name="inbox")
        for export, reason in ((single, "not a mailbox"), (received, "no mail sent from")):
            with self.assertRaisesRegex(ValueError, reason):
                sent_mail.collect(self.folder, [ME], export=export)
            self.assertTrue(export.exists())
        self.assertEqual(list(self.folder.iterdir()), [])

    def run_with(self, save, returncode=0):
        calls = []

        def run(command):
            calls.append(command)
            save(sent_name(command))
            return SimpleNamespace(returncode=returncode)

        def sent_name(command):
            task = next(part for part in command if "payload.task=" in part)
            return task.split("type this name: ")[1].split("\n")[0]

        with (
            patch.object(sent_mail.subprocess, "run", run),
            patch.object(sent_mail.shutil, "which", return_value="/usr/bin/mn"),
            patch.object(sent_mail.sys, "platform", "darwin"),
            patch.object(sent_mail.time, "sleep"),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            try:
                return calls, sent_mail.collect(
                    self.folder, [ME], downloads=self.downloads
                )
            except RuntimeError as exc:
                return calls, exc

    def test_computer_use_is_limited_to_mail_and_its_export_is_removed(self):
        unrelated = self.export(mail(7), name="my own export")
        calls, result = self.run_with(lambda name: self.export(mail(1), name=name))
        self.assertEqual(result["added"], 1)
        self.assertEqual(list(self.downloads.iterdir()), [unrelated])
        command = calls[0]
        self.assertEqual(command[1:4], ["blueprint", "run", "general_computer_use"])
        self.assertIn("inputs.payload.target_app_bundle_id=com.apple.mail", command)
        self.assertEqual(len(calls), 1)

    def test_a_failed_or_empty_run_is_reported(self):
        _, error = self.run_with(lambda name: None)
        self.assertRegex(str(error), "saved no sent-mail-")
        _, error = self.run_with(lambda name: self.export(mail(1), name=name), 1)
        self.assertRegex(str(error), "--export")
        self.assertEqual(len(list(self.downloads.iterdir())), 1)
        self.assertEqual(list(self.folder.iterdir()), [])

    def test_waits_until_mail_has_finished_writing(self):
        def grow():
            with (self.downloads / "slow.mbox" / "mbox").open("ab") as stream:
                stream.write(b"more")

        steps = iter(
            [lambda: None, lambda: self.export(mail(1), name="slow"), grow]
        )
        pauses = []

        def sleep(seconds):
            pauses.append(seconds)
            next(steps, lambda: None)()

        with patch.object(sent_mail.time, "sleep", sleep):
            saved = sent_mail.saved_export(self.downloads, "slow")
        self.assertEqual((saved.name, len(pauses)), ("slow.mbox", 4))

    def test_command_reports_problems_without_a_traceback(self):
        export = self.export(mail(1))
        out, err = io.StringIO(), io.StringIO()
        arguments = ["--folder", str(self.folder), "--export", str(export), "--author"]
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            self.assertEqual(sent_mail.main([*arguments, "not an address"]), 1)
            self.assertEqual(sent_mail.main([*arguments, ME]), 0)
        self.assertIn("full email addresses", err.getvalue())
        self.assertEqual(json.loads(out.getvalue())["added"], 1)


if __name__ == "__main__":
    unittest.main()
