"""Verify SIGINT preserves the pending request in the native Rust CLI."""

import argparse
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import selectors
import signal
import subprocess
import tempfile
from threading import Event, Thread
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLOSED = "Chat closed. Use status to see the saved state.\n"


class DelayedModel(BaseHTTPRequestHandler):
    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        request = json.loads(payload["messages"][0]["content"].rsplit("\nRequest JSON\n", 1)[1])
        self.server.request = request
        self.server.received.set()
        try:
            if not self.server.release.wait(10):
                return
            reply = json.dumps(
                {
                    "request_id": request["request_id"],
                    "kind": "prompt",
                    "prompt": "Create the shift handover.",
                }
            )
            data = json.dumps({"message": {"role": "assistant", "content": reply}}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            pass
        finally:
            self.server.finished.set()

    def log_message(self, _format, *_args):
        pass


@unittest.skipUnless(os.name == "posix", "Direct SIGINT delivery requires POSIX")
class InterruptChecks(unittest.TestCase):
    binary = ROOT / "target/release/prompt-forge"

    def setUp(self):
        directory = tempfile.TemporaryDirectory(prefix="prompt-forge-interrupt-")
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "session.sqlite3"
        self.server = HTTPServer(("127.0.0.1", 0), DelayedModel)
        self.addCleanup(self.server.server_close)
        self.server.received = Event()
        self.server.release = Event()
        self.server.finished = Event()
        self.server.request = None
        thread = Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.01}, daemon=True)
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(self.server.shutdown)
        self.addCleanup(self.server.release.set)

    def command(self, *args):
        return [self.binary, "--session", self.path, *args]

    def cli(self, *args):
        result = subprocess.run(
            self.command(*args), env={}, capture_output=True, text=True, timeout=5, check=True
        )
        return result.stdout

    def start_provider(self, command):
        process = subprocess.Popen(
            self.command(
                command,
                "--provider", "ollama",
                "--model", "interrupt-fixture",
                "--base-url", f"http://127.0.0.1:{self.server.server_port}",
                "--timeout", "15",
            ),
            env={}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        self.addCleanup(self.close_process, process)
        return process

    @staticmethod
    def close_process(process):
        if process.poll() is None:
            process.kill()
        process.communicate(timeout=5)

    def assert_interrupted_generation(self, command, *, replace=False):
        request = self.cli("start", "--draft", "Improve shift handover.")
        before = json.loads(self.cli("status"))
        process = self.start_provider(command)
        self.assertTrue(self.server.received.wait(5), "provider did not receive the request")
        self.assertEqual(self.server.request["request_id"], before["request_id"])
        self.assertEqual(json.loads(self.cli("status")), {**before, "phase": "sending"})

        if replace:
            request = self.cli("reply", "Write one page for outgoing staff.")
            replacement = json.loads(self.cli("status"))
            self.assertNotEqual(replacement["request_id"], before["request_id"])
            before = replacement

        process.send_signal(signal.SIGINT)
        process.wait(timeout=5)
        stdout, stderr = process.communicate(timeout=5)
        if command == "chat":
            self.assertEqual(process.returncode, 0, stderr)
            self.assertTrue(stdout.decode().endswith(CLOSED), stdout)
            self.assertEqual(stderr, b"")
        else:
            self.assertEqual(process.returncode, 130, stderr)
            self.assertEqual(stdout, b"")
            self.assertEqual(stderr, b"prompt-forge: Interrupted.\n")
        self.server.release.set()
        self.assertTrue(self.server.finished.wait(5), "provider did not finish the delayed response")
        self.assertEqual(json.loads(self.cli("status")), before)
        self.assertEqual(self.cli("request"), request)

    def test_run_preserves_request_on_sigint(self):
        self.assert_interrupted_generation("run")

    def test_chat_preserves_request_on_sigint(self):
        self.assert_interrupted_generation("chat")

    def test_run_preserves_replacement_on_sigint(self):
        self.assert_interrupted_generation("run", replace=True)

    def test_chat_can_interrupt_waiting_for_input(self):
        process = self.start_provider("chat")
        prompt = b"What idea would you like to refine? "
        output = bytearray()
        with selectors.DefaultSelector() as selector:
            selector.register(process.stdout, selectors.EVENT_READ)
            while prompt not in output:
                self.assertTrue(selector.select(5), "interactive prompt did not appear")
                chunk = os.read(process.stdout.fileno(), 4096)
                self.assertTrue(chunk, "stdout closed before the interactive prompt")
                output.extend(chunk)
        process.send_signal(signal.SIGINT)
        process.wait(timeout=5)
        stdout, stderr = process.communicate(timeout=5)
        output.extend(stdout)
        self.assertEqual(process.returncode, 0, stderr)
        self.assertTrue(output.decode().endswith(CLOSED), output)
        self.assertFalse(self.path.exists())


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", "--bin", type=Path, default=InterruptChecks.binary)
    options, unittest_args = parser.parse_known_args()
    InterruptChecks.binary = options.binary.resolve()
    unittest.main(argv=[__file__, *unittest_args])
