"""Project-local SQLite inbox and restart checkpoints."""

from datetime import datetime, timezone
import json
import os
import sqlite3
import tempfile

from .protocol import Rejected, canonical

TERMINAL = {"saved", "failed", "conflict", "superseded"}


def atomic_json(path, value):
    descriptor, temporary = tempfile.mkstemp(dir=path.parent, suffix=".tmp")
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8", newline="\n") as stream:
            json.dump(value, stream, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def make_receipt(envelope):
    return {
        "delivery_id": envelope["delivery_id"], "project_id": envelope["project_id"],
        "profile": envelope["profile"], "sequence": envelope["sequence"],
        "desired_hash": envelope["desired_hash"], "state": "accepted", "stage": "accepted",
        "objects": {}, "conflicts": [], "errors": [], "saved_at": None,
    }


class Ledger:
    def __init__(self, path):
        self.db = sqlite3.connect(path)
        self.db.execute("PRAGMA journal_mode=WAL")
        self.db.execute("PRAGMA synchronous=FULL")
        self.db.executescript("""
CREATE TABLE IF NOT EXISTS delivery (
    id TEXT PRIMARY KEY, asset TEXT NOT NULL, profile TEXT NOT NULL, sequence INTEGER NOT NULL,
    state TEXT NOT NULL, body TEXT NOT NULL, receipt TEXT NOT NULL, progress TEXT NOT NULL,
    UNIQUE (asset, profile, sequence)
);
CREATE INDEX IF NOT EXISTS delivery_pending ON delivery (state, sequence);
CREATE TABLE IF NOT EXISTS managed (
    asset TEXT NOT NULL, profile TEXT NOT NULL, role TEXT NOT NULL, path TEXT NOT NULL, values_json TEXT NOT NULL,
    PRIMARY KEY (asset, profile, role)
);
CREATE TABLE IF NOT EXISTS profile (
    id TEXT NOT NULL, revision INTEGER NOT NULL, definition TEXT NOT NULL,
    PRIMARY KEY (id, revision)
);
""")

    def register_profiles(self, profiles):
        with self.db:
            for (profile_id, revision), profile in profiles.items():
                definition = canonical(profile)
                previous = self.db.execute("SELECT definition FROM profile WHERE id=? AND revision=?",
                                           (profile_id, revision)).fetchone()
                if previous and previous[0] != definition:
                    raise Rejected(f"Profile {profile_id} revision {revision} changed; increment its revision")
                self.db.execute("INSERT OR IGNORE INTO profile VALUES (?, ?, ?)",
                                (profile_id, revision, definition))

    def get(self, delivery_id):
        found = self.db.execute("SELECT receipt FROM delivery WHERE id = ?", (delivery_id,)).fetchone()
        return json.loads(found[0]) if found else None

    def accept(self, envelope):
        body = canonical(envelope)
        delivery_id = envelope["delivery_id"]
        with self.db:
            found = self.db.execute("SELECT body, receipt FROM delivery WHERE id = ?", (delivery_id,)).fetchone()
            if found:
                if found[0] != body:
                    raise Rejected("Delivery UUID already has different content", 409)
                return 200, json.loads(found[1])
            receipt = make_receipt(envelope)
            try:
                self.db.execute(
                    "INSERT INTO delivery VALUES (?, ?, ?, ?, 'accepted', ?, ?, '{}')",
                    (delivery_id, envelope["asset_id"], envelope["profile"]["id"],
                     envelope["sequence"], body, canonical(receipt)),
                )
            except sqlite3.IntegrityError as error:
                raise Rejected("Sequence already assigned to another delivery", 409) from error
        return 202, receipt

    def next_job(self):
        while True:
            row = self.db.execute("""
SELECT body, receipt, progress, sequence, (
    SELECT MAX(newer.sequence) FROM delivery AS newer
    WHERE newer.asset = candidate.asset AND newer.profile = candidate.profile
) FROM delivery AS candidate
WHERE state IN ('applying', 'accepted')
ORDER BY CASE state WHEN 'applying' THEN 0 ELSE 1 END, rowid LIMIT 1
""").fetchone()
            if row is None:
                return None
            envelope, receipt, progress = map(json.loads, row[:3])
            if receipt["state"] == "accepted" and row[3] < row[4]:
                self.finish(receipt, "superseded", progress)
                yield receipt, None, None
                continue
            receipt["state"] = "applying"
            self.write(receipt, progress)
            yield receipt, envelope, progress
            return

    def managed(self, envelope, role):
        found = self.db.execute(
            "SELECT path, values_json FROM managed WHERE asset=? AND profile=? AND role=?",
            (envelope["asset_id"], envelope["profile"]["id"], role),
        ).fetchone()
        return (found[0], json.loads(found[1])) if found else (None, {})

    def mark_started(self, receipt, progress, stage, plan):
        progress.setdefault("plans", {})[stage] = plan
        receipt["stage"] = stage
        self.write(receipt, progress)

    def mark_saved(self, envelope, receipt, progress, stage, role, path, values):
        progress.setdefault("saved", {})[stage] = path
        receipt["objects"][role] = path
        with self.db:
            self.db.execute("""
INSERT INTO managed VALUES (?, ?, ?, ?, ?)
ON CONFLICT(asset, profile, role) DO UPDATE SET path=excluded.path, values_json=excluded.values_json
""", (envelope["asset_id"], envelope["profile"]["id"], role, path, canonical(values)))
            self._update(receipt, progress)

    def _update(self, receipt, progress):
        self.db.execute("UPDATE delivery SET state=?, receipt=?, progress=? WHERE id=?",
                        (receipt["state"], canonical(receipt), canonical(progress), receipt["delivery_id"]))

    def write(self, receipt, progress):
        with self.db:
            self._update(receipt, progress)

    def finish(self, receipt, state, progress):
        receipt["state"] = state
        if state == "saved":
            receipt["stage"] = "complete"
            receipt["saved_at"] = datetime.now(timezone.utc).isoformat().replace("+00:00", "Z")
        self.write(receipt, progress)

    def terminal_receipts(self):
        for row in self.db.execute("SELECT receipt FROM delivery WHERE state IN ('saved','failed','conflict','superseded')"):
            yield json.loads(row[0])
