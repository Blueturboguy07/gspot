"""A stand-in for publikhq.com on 127.0.0.1:<port>, for CI runners without a publik account.

GSpot opens with "Sign in with publik" and waits for GET /wallet to say "claimed". This says so.
No real key or token is involved. Use: python3 fake_publik.py 47332 (and PUBLIK_ORIGIN for the app).
"""
import json
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

PORT = int(sys.argv[1])
WALLET = {"claim_state": "claimed", "balance_micros": 0, "plan": {"kind": "plan", "label": "CI plan"}, "account": {"handle": "ci"}, "top_up_url": "https://publikhq.com/wallet"}
INSTALL = {"key": "pk_ci_fake", "base_url": f"http://127.0.0.1:{PORT}/api/v1", "install_id": "00000000-0000-4000-8000-000000000000", "claim_url": "https://publikhq.com/claim/CI"}


class Handler(BaseHTTPRequestHandler):
    def _send(self, code, body=None):
        data = b"" if body is None else json.dumps(body).encode()
        self.send_response(code)
        if body is not None:
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self._send(200, WALLET) if self.path == "/api/v1/wallet" else self._send(204)

    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length") or 0))
        self._send(201, INSTALL) if self.path == "/api/v1/installs" else self._send(204)

    def log_message(self, *a):
        pass


HTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
