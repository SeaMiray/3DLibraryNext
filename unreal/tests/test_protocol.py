import copy
import hashlib
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
from queue import Queue
import sys
import tempfile
import threading
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "3DLibraryNextBridge/Content/Python"))

from library_next_bridge.ledger import Ledger  # noqa: E402
from library_next_bridge.merge import choose  # noqa: E402
from library_next_bridge.protocol import (  # noqa: E402
    DESIRED_FIELDS, Rejected, canonical, load_json, validate, validate_path,
)
from library_next_bridge.transport import Handler  # noqa: E402

PROJECT = "54890be8-60d8-4bd0-b38b-c87ddabaa9a1"
ASSET = "a48632ed-2529-44df-a861-c27d0db5bfca"
ROOT = "library"
PROFILE = {"id": "environment-static", "revision": 1}
IDS = ["1c0a783b-379b-4634-8a99-81d4471358b1",
       "95f39887-1af1-4d60-af06-8944bcb58952",
       "2b6dbc3c-85f7-4aaa-9020-4bab6fa16c15"]


def fixture_hash(text):
    # The protocol accepts an injected digest function. The live Editor calls FBlake3.
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def set_digest(envelope):
    envelope["desired_hash"] = fixture_hash(canonical({field: envelope[field] for field in DESIRED_FIELDS}))
    return envelope


def delivery(index=0):
    entry = "assets/建物/1/Building.fbx"
    return set_digest({
        "protocol_major": 1, "project_id": PROJECT, "delivery_id": IDS[index],
        "sequence": index + 1, "asset_id": ASSET, "profile": dict(PROFILE),
        "source_rev": 1, "edit_rev": 1,
        "source": {
            "root_id": ROOT, "entrypoint": entry,
            "files": [{"path": entry, "role": "model", "byte_length": 3, "blake3": "4" * 64}],
        },
        "conversion_recipe": "fixture", "placement": {"area_ids": [], "spawn_weight": None, "max_slope_deg": None},
        "material_bindings": [{"slot": "wall", "base_color": None, "normal": None, "orm": None}],
    })


class ProtocolTests(unittest.TestCase):
    def check(self, envelope):
        return validate(envelope, PROJECT, {(PROFILE["id"], 1)}, {ROOT}, fixture_hash)

    def test_canonical_numeric_boundaries_and_unicode_order(self):
        self.assertEqual(canonical([0.0, -0.0, 1e21, 1e20, 1e-6, 1e-7, 1.2345, 5e-324]),
                         "[0,0,1e+21,100000000000000000000,0.000001,1e-7,1.2345,5e-324]")
        self.assertEqual(canonical({"\uE000": "屋上", "\U00010000": "\r\n"}),
                         '{"𐀀":"\\r\\n","\uE000":"屋上"}')
        with self.assertRaises(Rejected):
            canonical(2**53)

    def test_duplicate_keys_and_unusable_paths(self):
        with self.assertRaises(Rejected):
            load_json(b'{"asset_id":1,"asset_id":2}')
        for path in ("../file", "a/../file", "D:/file", "a\\file", "a//file", "/a", "b/CON.png", "a/evil.txt:stream"):
            with self.subTest(path=path), self.assertRaises(Rejected):
                validate_path(path)

    def test_good_envelope_bad_hash_and_texture_role(self):
        envelope = delivery()
        self.assertEqual(self.check(envelope), envelope)
        envelope["placement"]["spawn_weight"] = 3.0
        with self.assertRaisesRegex(Rejected, "hash mismatch"):
            self.check(envelope)
        self.check(set_digest(envelope))
        envelope["material_bindings"][0]["orm"] = envelope["source"]["entrypoint"]
        with self.assertRaisesRegex(Rejected, "Texture absent"):
            self.check(set_digest(envelope))

    def test_edit_revision_does_not_change_desired_hash(self):
        envelope = delivery()
        original = envelope["desired_hash"]
        envelope["edit_rev"] += 1
        self.assertEqual(original, self.check(envelope)["desired_hash"])


class LedgerTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name) / "test.sqlite3"
        self.ledger = Ledger(self.path)

    def tearDown(self):
        self.ledger.db.close()
        self.dir.cleanup()

    def test_idempotency_and_immutability(self):
        envelope = delivery()
        self.assertEqual(self.ledger.accept(envelope)[0], 202)
        self.assertEqual(self.ledger.accept(copy.deepcopy(envelope))[0], 200)
        envelope["edit_rev"] += 1
        with self.assertRaises(Rejected) as context:
            self.ledger.accept(envelope)
        self.assertEqual(context.exception.status, 409)

    def test_out_of_order_and_resume_saved_checkpoint(self):
        self.ledger.accept(delivery(1))
        self.ledger.accept(delivery(0))
        receipt, envelope, progress = list(self.ledger.next_job())[-1]
        self.assertEqual(self.ledger.get(IDS[0])["state"], "accepted")
        self.assertEqual(envelope["sequence"], 2)
        self.ledger.mark_started(receipt, progress, "mesh", {"expected": {"nanite": True}})
        self.ledger.mark_saved(envelope, receipt, progress, "mesh", "mesh", "/Game/House.House", {"nanite": True})
        self.ledger.db.close()
        self.ledger = Ledger(self.path)
        receipt, envelope, progress = list(self.ledger.next_job())[0]
        self.assertEqual(progress["saved"]["mesh"], "/Game/House.House")
        self.assertEqual(self.ledger.managed(envelope, "mesh"), ("/Game/House.House", {"nanite": True}))
        self.ledger.finish(receipt, "saved", progress)
        terminal_receipt, old_delivery, _ = list(self.ledger.next_job())[0]
        self.assertEqual(terminal_receipt["state"], "superseded")
        self.assertIsNone(old_delivery)

    def test_profile_revision_is_immutable(self):
        identity = (PROFILE["id"], 1)
        self.ledger.register_profiles({identity: {"nanite": False}})
        with self.assertRaisesRegex(Rejected, "increment its revision"):
            self.ledger.register_profiles({identity: {"nanite": True}})


class MergeTests(unittest.TestCase):
    def test_field_ownership(self):
        conflicts = []
        self.assertEqual(choose("weight", 1, 2, 1, False, conflicts), (2, 1))
        self.assertEqual(choose("weight", 1, 1, 3, False, conflicts), (3, 3))
        self.assertEqual(choose("weight", 1, 2, 2, False, conflicts), (2, 2))
        self.assertEqual(choose("weight", 1, 2, 3, False, conflicts), (2, 1))
        self.assertEqual(conflicts, [{"field": "weight", "previous": 1, "current": 2, "desired": 3}])


class TransportTests(unittest.TestCase):
    def setUp(self):
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.service = SimpleNamespace(
            authorization=b"Bearer fixture-token", hello={"project_id": PROJECT}, requests=Queue(maxsize=1),
        )
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=2)

    def request(self, method, path, headers, body=None):
        connection = HTTPConnection("127.0.0.1", self.server.server_port, timeout=3)
        try:
            connection.request(method, path, body=body, headers=headers)
            response = connection.getresponse()
            return response.status, json.loads(response.read())
        finally:
            connection.close()

    def test_authentication_origin_and_hello(self):
        self.assertEqual(self.request("GET", "/v1/hello", {})[0], 401)
        headers = {"Authorization": "Bearer fixture-token"}
        self.assertEqual(self.request("GET", "/v1/hello", headers), (200, {"project_id": PROJECT}))
        self.assertEqual(self.request("GET", "/v1/hello", {**headers, "Origin": "null"})[0], 401)

    def test_put_is_forwarded_to_queue(self):
        import concurrent.futures

        envelope = delivery()
        headers = {"Authorization": "Bearer fixture-token", "Content-Type": "application/json"}
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as tasks:
            reply = tasks.submit(self.request, "PUT", f"/v1/jobs/{envelope['delivery_id']}", headers,
                                 json.dumps(envelope).encode("utf-8"))
            method, delivery_id, body, answer = self.server.service.requests.get(timeout=2)
            answer.put_nowait((202, {"state": "accepted"}))
            self.assertEqual((method, delivery_id, body), ("PUT", IDS[0], envelope))
            self.assertEqual(reply.result(), (202, {"state": "accepted"}))


if __name__ == "__main__":
    unittest.main()
