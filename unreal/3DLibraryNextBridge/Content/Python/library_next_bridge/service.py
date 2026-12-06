"""Editor startup and a loopback-only transport. Unreal API calls stay on the editor thread."""

import atexit
from http.server import ThreadingHTTPServer
import json
import msvcrt
import os
from pathlib import Path
from queue import Empty, Queue
import re
import secrets
import sqlite3
import threading
import time
import uuid

import unreal

from .importer import ImportFailure, apply
from .ledger import Ledger, atomic_json, make_receipt
from .protocol import CHANNELS, MAX_BODY, Rejected, load_json, path_key, positive_int, require, uuid_string, validate
from .transport import Handler

_SERVICE = None
DESTINATION = re.compile(r"/Game(?:/[A-Za-z0-9_]+)+\Z")
MATERIAL_PATH = re.compile(r"/Game(?:/[A-Za-z0-9_]+)+\.[A-Za-z0-9_]+\Z")


def load_config(path):
    config = json.loads(path.read_text(encoding="utf-8-sig"))
    require(uuid_string(config.get("project_id")), "Set project_id to a lowercase UUID")
    roots = {}
    for root_id, path in config["roots"].items():
        root = Path(path).resolve()
        require(root.is_absolute() and Path(path).is_absolute(), "A paired library path must be absolute")
        roots[root_id] = root
    profiles = {}
    for profile in config["profiles"]:
        profile_id = profile["id"]
        revision = profile["revision"]
        require(isinstance(profile_id, str) and re.fullmatch(r"[a-z][a-z0-9_-]{0,47}", profile_id),
                "Invalid profile ID")
        require(positive_int(revision), "Invalid profile revision")
        require((profile_id, revision) not in profiles, "Duplicate profile revision")
        require(DESTINATION.fullmatch(profile["destination"]), "Expected a derived folder under /Game")
        require(MATERIAL_PATH.fullmatch(profile["parent_material"]), "Expected a /Game material asset path")
        names = profile["texture_parameters"]
        require(set(names) == set(CHANNELS) and all(isinstance(name, str) and name.strip() for name in names.values()),
                "Configure a texture parameter for each channel")
        require(len({path_key(name) for name in names.values()}) == len(CHANNELS), "Texture parameters must be distinct")
        require(type(profile["nanite"]) is bool and profile["collision"] in ("preserve", "generate_initial"),
                "Invalid Nanite or collision settings")
        require(type(profile.get("force_front_x_axis", False)) is bool, "Invalid front axis setting")
        require(type(profile.get("normal_flip_green", False)) is bool, "Invalid normal green-channel setting")
        scale = profile.get("import_uniform_scale", 1.0)
        require(type(scale) in (int, float) and 0 < scale <= 1000, "Invalid import scale")
        aliases = profile.get("slot_aliases", {})
        require(isinstance(aliases, dict) and all(isinstance(item, str) and item.strip() for item in aliases.values()),
                "Invalid slot aliases")
        areas = profile["area_ids"]
        require(isinstance(areas, list) and all(isinstance(area, str) and area.strip() for area in areas),
                "Invalid profile area dictionary")
        defaults = profile["placement_defaults"]
        require(set(defaults) == {"spawn_weight", "max_slope_deg"} and
                type(defaults["spawn_weight"]) in (int, float) and 0 <= defaults["spawn_weight"] <= (1 << 53) - 1 and
                type(defaults["max_slope_deg"]) in (int, float) and 0 <= defaults["max_slope_deg"] <= 90,
                "Invalid placement defaults")
        profiles[(profile_id, revision)] = profile
    require(bool(profiles) and bool(roots), "Configure at least one profile and paired library")
    return config["project_id"], roots, profiles


class EditorService:
    def __init__(self, project_path, project_id, roots, profiles):
        self.directory = Path(os.environ["LOCALAPPDATA"]) / "3DLibraryNext" / "ue" / project_id
        self.incoming = self.directory / "spool" / "incoming"
        self.receipts = self.directory / "spool" / "receipts"
        self.rejected = self.directory / "spool" / "rejected"
        self.staged = self.directory / "staged"
        for directory in (self.incoming, self.receipts, self.rejected, self.staged):
            directory.mkdir(parents=True, exist_ok=True)
        self.project_path = project_path
        self.project_id = project_id
        self.roots = roots
        self.profiles = profiles
        self.requests = Queue(maxsize=64)
        self.next_scan = 0
        self.spool_retry = {}
        self.needs_publication = {}
        self.tick_handle = None
        self.ledger = None
        self.server = None
        self.thread = None
        self.connection = self.directory / "connection.json"
        self.instance_id = str(uuid.uuid4())
        self.lock = (self.directory / "editor.lock").open("a+b")
        try:
            self._initialize()
        except BaseException:
            self.close()
            raise

    def _initialize(self):
        self.lock.seek(0)
        try:
            msvcrt.locking(self.lock.fileno(), msvcrt.LK_NBLCK, 1)
        except OSError as error:
            raise RuntimeError("Another Editor already owns this project ID") from error

        if self.connection.exists():
            self.connection.unlink()
        identity = self.directory / "project.json"
        if identity.exists():
            require(Path(json.loads(identity.read_text(encoding="utf-8"))["project_dir"]) == self.project_path,
                    "This project ID is registered to another directory; set a fresh UUID for a copied project")
        else:
            atomic_json(identity, {"project_id": self.project_id, "project_dir": str(self.project_path)})

        self.ledger = Ledger(self.directory / "inbox.sqlite3")
        self.ledger.register_profiles(self.profiles)
        for receipt in self.ledger.terminal_receipts():
            if not (self.receipts / f"{receipt['delivery_id']}.json").exists():
                self.needs_publication[receipt["delivery_id"]] = receipt

        profile_info = [{"id": name, "revision": rev} for name, rev in sorted(self.profiles)]
        self.hello = {"project_id": self.project_id, "project_name": self.project_path.name,
                      "instance_id": self.instance_id, "protocol_major": 1,
                      "ue_version": unreal.SystemLibrary.get_engine_version(),
                      "plugin_version": "0.1.0", "formats": ["fbx"], "profiles": profile_info}
        token = secrets.token_urlsafe(32)
        self.authorization = f"Bearer {token}".encode("ascii")
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.service = self
        atomic_json(self.directory / "target.json", {
            "project_id": self.project_id, "project_name": self.hello["project_name"],
            "profiles": profile_info,
        })
        atomic_json(self.connection, {
            **self.hello, "port": self.server.server_port, "token": token,
        })
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True, name="LibraryNextHTTP")
        self.thread.start()
        self.tick_handle = unreal.register_slate_post_tick_callback(self.tick)
        atexit.register(self.close)

    def close(self):
        if self.tick_handle is not None:
            unreal.unregister_slate_post_tick_callback(self.tick_handle)
            self.tick_handle = None
        if self.thread is not None and self.thread.is_alive():
            self.server.shutdown()
            self.thread.join()
        if self.server is not None:
            self.server.server_close()
            self.server = None
        if self.connection.exists():
            try:
                state = json.loads(self.connection.read_text(encoding="utf-8"))
                if state.get("instance_id") == self.instance_id:
                    self.connection.unlink()
            except (ValueError, OSError):
                pass
        if self.ledger is not None:
            self.ledger.db.close()
            self.ledger = None
        if not self.lock.closed:
            self.lock.close()

    def _accept(self, delivery_id, envelope):
        validate(envelope, self.project_id, self.profiles, self.roots, self._hash)
        require(envelope["delivery_id"] == delivery_id, "Filename or route must match delivery_id")
        return self.ledger.accept(envelope)

    @staticmethod
    def _hash(text):
        return unreal.LibraryNextEditorLibrary.blake3_text(text).lower()

    def _serve_requests(self):
        for _ in range(32):
            try:
                method, delivery_id, envelope, answer = self.requests.get_nowait()
            except Empty:
                break
            try:
                if method == "GET":
                    receipt = self.ledger.get(delivery_id)
                    reply = (200, receipt) if receipt else (404, {"error": "Delivery not found"})
                else:
                    reply = self._accept(delivery_id, envelope)
            except Rejected as error:
                reply = (error.status, {"error": str(error)})
            except Exception as error:
                unreal.log_warning(f"LibraryNext HTTP: {error}")
                reply = (503, {"error": "Receiver could not persist delivery"})
            answer.put_nowait(reply)

    def _scan_spool(self):
        now = time.monotonic()
        self.spool_retry = {name: deadline for name, deadline in self.spool_retry.items() if deadline > now}
        ready = (path for path in sorted(self.incoming.glob("*.json")) if path.name not in self.spool_retry)
        for index, path in enumerate(ready):
            if index == 64:
                return False
            envelope = None
            try:
                with path.open("rb") as stream:
                    envelope = load_json(stream.read(MAX_BODY + 1))
                _, receipt = self._accept(path.stem, envelope)
                if receipt["state"] in {"saved", "failed", "conflict", "superseded"}:
                    self.needs_publication[path.stem] = receipt
                path.unlink(missing_ok=True)
            except Rejected as error:
                unreal.log_warning(f"LibraryNext spool {path.name}: {error}")
                if (uuid_string(path.stem) and isinstance(envelope, dict)
                        and envelope.get("delivery_id") == path.stem and envelope.get("project_id") == self.project_id
                        and isinstance(envelope.get("desired_hash"), str) and self.ledger.get(path.stem) is None):
                    try:
                        receipt = make_receipt(envelope)
                        receipt["state"], receipt["stage"] = "failed", "validation"
                        receipt["errors"].append({"code": "invalid_envelope", "message": str(error), "retryable": False})
                        self.needs_publication[path.stem] = receipt
                    except KeyError:
                        pass
                try:
                    os.replace(path, self.rejected / path.name)
                except OSError as move_error:
                    unreal.log_warning(f"LibraryNext quarantine: {move_error}")
                    self.spool_retry[path.name] = now + 5
            except OSError as error:
                unreal.log_warning(f"LibraryNext spool I/O: {error}")
                self.spool_retry[path.name] = now + 5
        return True

    def _publish(self):
        for delivery_id, receipt in list(self.needs_publication.items()):
            try:
                atomic_json(self.receipts / f"{delivery_id}.json", receipt)
            except OSError as error:
                unreal.log_warning(f"LibraryNext receipt: {error}")
            else:
                del self.needs_publication[delivery_id]

    def tick(self, _delta):
        self._serve_requests()
        now = time.monotonic()
        if now < self.next_scan:
            return
        self.next_scan = now + 0.5
        try:
            spool_drained = self._scan_spool()
        except sqlite3.Error as error:
            unreal.log_warning(f"LibraryNext journal unavailable; will retry: {error}")
            return
        self._publish()
        if not spool_drained or not self.requests.empty():
            return
        if unreal.AssetRegistryHelpers.get_asset_registry().is_loading_assets():
            return
        editor = unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem)
        if editor.get_game_world():
            return
        try:
            for receipt, envelope, progress in self.ledger.next_job():
                if envelope is not None:
                    self._apply(receipt, envelope, progress)
                self.needs_publication[receipt["delivery_id"]] = receipt
        except sqlite3.Error as error:
            unreal.log_warning(f"LibraryNext journal unavailable; will retry: {error}")
        self._publish()

    def _apply(self, receipt, envelope, progress):
        profile = self.profiles.get((envelope["profile"]["id"], envelope["profile"]["revision"]))
        root = self.roots.get(envelope["source"]["root_id"])
        try:
            if profile is None or root is None:
                raise ImportFailure("profile_unavailable", "Configure the delivery's profile and library root", True)
            apply(self.ledger, receipt, envelope, progress, profile, root, self.staged, self.project_path)
        except ImportFailure as error:
            receipt["errors"].append({"code": error.code, "message": str(error), "retryable": error.retryable})
            state = "conflict" if error.code == "ownership_conflict" else "failed"
        except sqlite3.Error:
            raise
        except Exception as error:
            unreal.log_warning(f"LibraryNext import: {error}")
            receipt["errors"].append({"code": "editor_operation", "message": str(error), "retryable": True})
            state = "failed"
        else:
            state = "conflict" if receipt["conflicts"] else "saved"
        self.ledger.finish(receipt, state, progress)


def start_editor_service():
    global _SERVICE
    if _SERVICE is not None or unreal.LibraryNextEditorLibrary.is_commandlet_mode():
        return
    project_path = Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_dir())).resolve()
    config = project_path / "Config" / "LibraryNextBridge.json"
    if not config.is_file():
        unreal.log("LibraryNext bridge is waiting for Config/LibraryNextBridge.json")
        return
    try:
        project_id, roots, profiles = load_config(config)
        _SERVICE = EditorService(project_path, project_id, roots, profiles)
    except (KeyError, TypeError, ValueError, OSError, RuntimeError) as error:
        unreal.log_error(f"LibraryNext bridge startup: {error}")
