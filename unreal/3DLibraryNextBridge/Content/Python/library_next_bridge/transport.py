"""Loopback HTTP receiver. The editor thread consumes the request queue."""

import hmac
from http.server import BaseHTTPRequestHandler
import json
from queue import Empty, Full, Queue

from .protocol import MAX_BODY, Rejected, load_json, require, uuid_string


class Handler(BaseHTTPRequestHandler):
    server_version = "3DLibraryNext/1"

    def setup(self):
        self.request.settimeout(5)
        super().setup()

    def log_message(self, _format, *_args):
        pass

    def _reply(self, code, document):
        encoded = json.dumps(document, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        try:
            self.send_response(code)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(encoded)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(encoded)
        except (ConnectionError, TimeoutError):
            pass

    def _dispatch(self, method):
        service = self.server.service
        if self.headers.get("Host") not in (f"127.0.0.1:{self.server.server_port}", f"localhost:{self.server.server_port}"):
            self._reply(400, {"error": "Unexpected Host"})
            return
        auth = self.headers.get("Authorization", "").encode("utf-8")
        if self.headers.get("Origin") or not hmac.compare_digest(auth, service.authorization):
            self._reply(401, {"error": "Authentication required"})
            return
        if method == "GET" and self.path == "/v1/hello":
            self._reply(200, service.hello)
            return
        prefix = "/v1/jobs/"
        delivery_id = self.path.removeprefix(prefix)
        if not self.path.startswith(prefix) or not uuid_string(delivery_id):
            self._reply(404, {"error": "Unknown route"})
            return
        try:
            body = None
            if method == "PUT":
                lengths = self.headers.get_all("Content-Length", [])
                require(len(lengths) == 1 and not self.headers.get("Transfer-Encoding"),
                        "Send one Content-Length and no Transfer-Encoding")
                length = int(lengths[0])
                require(0 < length <= MAX_BODY, "Invalid envelope size")
                require(self.headers.get_content_type() == "application/json", "Expected JSON content")
                payload = self.rfile.read(length)
                require(len(payload) == length, "Incomplete envelope")
                body = load_json(payload)
            result = Queue(maxsize=1)
            service.requests.put_nowait((method, delivery_id, body, result))
            self._reply(*result.get(timeout=15))
        except Rejected as error:
            self._reply(error.status, {"error": str(error)})
        except (ValueError, TimeoutError) as error:
            self._reply(400, {"error": str(error)})
        except (Empty, Full):
            self._reply(503, {"error": "Editor is busy; retry delivery"})

    def do_GET(self):
        self._dispatch("GET")

    def do_PUT(self):
        self._dispatch("PUT")
