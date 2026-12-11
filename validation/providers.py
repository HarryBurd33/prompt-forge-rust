"""Exercise native Prompt Forge providers and chat against a loopback HTTP fixture."""

import argparse
from collections import deque
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
from threading import Thread
import unittest

ROOT = Path(__file__).resolve().parents[1]
TOKEN = "synthetic-fixture-token"
PRIVATE_BODY = "synthetic-private-response-text"
IDEA = "Make the café shift handover easier."
FINAL_PROMPT = "Create Shift.xlsx for incoming café shift leads."
TEST_MODEL = "fixture-model"


def request_envelope(text):
    return json.loads(text.rsplit("Request JSON\n", 1)[1])


def model_reply(payload, *, wrong_id=False):
    envelope = request_envelope(payload["messages"][0]["content"])
    reply = {"request_id": "stale-id" if wrong_id else envelope["request_id"]}
    if envelope["mode"] == "finalize":
        reply.update(kind="prompt", prompt=FINAL_PROMPT)
    else:
        reply.update(kind="clarify", missing="The audience is unspecified.", question="Who receives the handover?")
    return json.dumps(reply, ensure_ascii=False)


def provider_response(provider, *, wrong_id=False):
    def respond(payload):
        reply = model_reply(payload, wrong_id=wrong_id)
        if provider == "ollama":
            value = {"message": {"role": "assistant", "content": reply}}
        elif provider == "openai-compatible":
            value = {"choices": [{"message": {"role": "assistant", "content": reply}}]}
        else:
            split = len(reply) // 2
            value = {"content": [
                {"type": "text", "text": reply[:split]},
                {"type": "thinking", "thinking": "ignored"},
                {"type": "text", "text": reply[split:]},
            ]}
        return 200, {}, json.dumps(value).encode()
    return respond


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.respond(json.loads(body))

    def do_GET(self):
        self.respond(None)

    def respond(self, payload):
        headers = {name.lower(): value for name, value in self.headers.items()}
        self.server.requests.append((self.command, self.path, headers, payload))
        if self.server.replies:
            status, response_headers, body = self.server.replies.popleft()(payload)
        else:
            status, response_headers, body = 500, {}, b"Unexpected request"
        self.send_response(status)
        for name, value in {"Content-Type": "application/json", **response_headers}.items():
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            # Bounded clients may close the response as soon as the limit is reached.
            pass

    def log_message(self, _format, *_args):
        pass


class ProviderChecks(unittest.TestCase):
    binary = ROOT / "target/release/prompt-forge"

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(prefix="prompt-forge-providers-")
        self.addCleanup(self.directory.cleanup)
        self.server = HTTPServer(("127.0.0.1", 0), Handler)
        self.addCleanup(self.server.server_close)
        thread = Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.01}, daemon=True)
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(self.server.shutdown)
        self.server.requests = []
        self.server.replies = deque()
        self.base_url = f"http://127.0.0.1:{self.server.server_port}"
        self.session = Path(self.directory.name) / "session.sqlite3"
        # Start each child with synthetic values and no inherited credentials or proxy configuration.
        self.environment = {
            "OPENAI_API_KEY": TOKEN,
            "ANTHROPIC_API_KEY": TOKEN,
            "OLLAMA_API_KEY": TOKEN,
            "FIXTURE_API_KEY": TOKEN,
        }

    def cli(self, *args, text=None, error=None):
        result = subprocess.run(
            [self.binary, "--session", self.session, *args],
            env=self.environment, input=text, capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(result.returncode, int(error is not None), result.stdout + result.stderr)
        self.assertNotIn(TOKEN, result.stderr + result.stdout)
        self.assertNotIn(PRIVATE_BODY, result.stderr + result.stdout)
        if error is not None:
            self.assertIn(error, result.stderr)
        return result.stdout

    def provider(self, name="ollama", *options, method="run", path="", base_url=None, text=None, error=None):
        return self.cli(
            method, "--provider", name, "--model", TEST_MODEL, "--timeout", "3",
            "--base-url", base_url or self.base_url + path, *options, text=text, error=error,
        )

    def assert_pending(self, request, status):
        self.assertEqual(self.cli("request"), request)
        self.assertEqual(json.loads(self.cli("status")), status)
        self.assertEqual(status["phase"], "awaiting_model")

    def test_endpoint_payload_headers_and_explicit_keys(self):
        adapters = [
            ("ollama", "/fixture/", "/fixture/api/chat"),
            ("openai-compatible", "/fixture/v1/", "/fixture/v1/chat/completions"),
            ("anthropic", "/fixture/", "/fixture/v1/messages"),
        ]
        for name, prefix, endpoint in adapters:
            for explicit in (False, True):
                with self.subTest(provider=name, explicit_key=explicit):
                    self.session = Path(self.directory.name) / f"{name}-{explicit}.sqlite3"
                    request = self.cli("start", IDEA)
                    self.server.replies.append(provider_response(name))
                    options = ("--api-key-env", "FIXTURE_API_KEY") if explicit else ()
                    self.assertIn("Who receives the handover?", self.provider(name, *options, path=prefix))
                    method, path, headers, payload = self.server.requests[-1]
                    self.assertEqual((method, path), ("POST", endpoint))
                    self.assertEqual(headers.get("content-type"), "application/json")
                    self.assertEqual(headers.get("accept"), "application/json")
                    self.assertTrue(headers.get("user-agent", "").startswith("prompt-forge-harness/"))
                    self.assertEqual(payload["model"], TEST_MODEL)
                    self.assertEqual(payload["messages"], [{"role": "user", "content": request.rstrip("\n")}])
                    if name == "anthropic":
                        self.assertEqual(headers.get("anthropic-version"), "2023-06-01")
                        self.assertEqual(headers.get("x-api-key"), TOKEN if explicit else None)
                        self.assertNotIn("authorization", headers)
                        self.assertNotIn("stream", payload)
                    else:
                        self.assertEqual(headers.get("authorization"), f"Bearer {TOKEN}" if explicit else None)
                        self.assertNotIn("x-api-key", headers)
                        self.assertIs(payload["stream"], False)
                    if name == "ollama":
                        self.assertNotIn("max_tokens", payload)
                    else:
                        self.assertEqual(payload["max_tokens"], 4096)
        self.assertEqual(len(self.server.requests), 6)
        self.assertFalse(self.server.replies)

    def test_redirect_is_rejected_even_with_explicit_key(self):
        request = self.cli("start", IDEA)
        status = json.loads(self.cli("status"))
        self.server.replies.append(lambda _: (302, {"Location": self.base_url + "/sink"}, PRIVATE_BODY.encode()))
        self.provider("ollama", "--api-key-env", "FIXTURE_API_KEY", error="redirects are not followed")
        self.assertEqual([(method, path) for method, path, _, _ in self.server.requests], [("POST", "/api/chat")])
        self.assert_pending(request, status)

    def test_bad_responses_preserve_the_same_request_for_retry(self):
        request = self.cli("start", IDEA)
        status = json.loads(self.cli("status"))
        failures = [
            ("HTTP 401", lambda _: (401, {}, PRIVATE_BODY.encode())),
            ("non-JSON response", lambda _: (200, {"Content-Type": "text/html"}, PRIVATE_BODY.encode())),
            ("invalid JSON", lambda _: (200, {}, PRIVATE_BODY.encode())),
            ("unexpected response shape", lambda _: (200, {}, b"[]")),
            ("configured size limit", lambda _: (200, {}, b" " * 2_000_001)),
            ("another request", provider_response("ollama", wrong_id=True)),
        ]
        for expected, reply in failures:
            with self.subTest(error=expected):
                self.server.replies.append(reply)
                self.provider(error=expected)
                self.assert_pending(request, status)
        self.server.replies.append(provider_response("ollama"))
        accepted = self.provider()
        self.assertEqual(self.cli("show"), accepted)
        self.assertIn("Who receives the handover?", accepted)
        self.assertEqual(len(self.server.requests), len(failures) + 1)
        for _, _, _, payload in self.server.requests:
            self.assertEqual(request_envelope(payload["messages"][0]["content"])["request_id"], status["request_id"])

    def test_interactive_finalize_persists_export_and_history(self):
        self.server.replies.extend([provider_response("ollama"), provider_response("ollama")])
        output = self.provider(method="chat", text=IDEA + "\n/finalize\n")
        self.assertIn("Who receives the handover?", output)
        self.assertIn(FINAL_PROMPT, output)
        self.assertIn("Final prompt saved", output)
        self.assertEqual(json.loads(self.cli("status"))["phase"], "finalized")
        self.assertEqual(self.cli("export"), FINAL_PROMPT + "\n")
        self.assertIn(IDEA, self.cli("brief"))
        envelopes = [request_envelope(payload["messages"][0]["content"]) for _, _, _, payload in self.server.requests]
        self.assertEqual([envelope["mode"] for envelope in envelopes], ["review", "finalize"])
        self.assertNotEqual(envelopes[0]["request_id"], envelopes[1]["request_id"])
        self.assertIn("Finalize. Prompt only.", json.dumps(envelopes[-1]["history"]))

    def test_non_loopback_requires_opt_in_and_https(self):
        request = self.cli("start", IDEA)
        status = json.loads(self.cli("status"))
        # An unspecified address is classified as non-loopback without a routable external target.
        address = f"http://0.0.0.0:{self.server.server_port}"
        self.provider(base_url=address, error="requires --allow-remote")
        self.provider("ollama", "--allow-remote", base_url=address, error="must use HTTPS")
        self.assertEqual(self.server.requests, [])
        self.assert_pending(request, status)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=ProviderChecks.binary)
    args = parser.parse_args()
    ProviderChecks.binary = args.bin.resolve(strict=True)
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(ProviderChecks)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    raise SystemExit(0 if result.wasSuccessful() else 1)


if __name__ == "__main__":
    main()
