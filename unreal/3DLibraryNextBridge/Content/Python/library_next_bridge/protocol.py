"""Validation shared by HTTP and on-disk deliveries."""

import json
import math
import re
import unicodedata
import uuid

MAX_BODY = 1024 * 1024
MAX_SAFE_INT = (1 << 53) - 1
CHANNELS = ("base_color", "normal", "orm")
DESIRED_FIELDS = ("project_id", "profile", "asset_id", "source", "placement",
                  "material_bindings", "conversion_recipe")
HASH = re.compile(r"[a-f0-9]{64}\Z")
BAD_COMPONENT = re.compile(r"[\x00-\x1f\\:*?\"<>|]")
DEVICE_NAME = re.compile(r"(?i)^(CON|PRN|AUX|NUL|COM[1-9¹²³]|LPT[1-9¹²³])(?:\.|$)")


class Rejected(ValueError):
    def __init__(self, message, status=422):
        super().__init__(message)
        self.status = status


def require(condition, message):
    if not condition:
        raise Rejected(message)


def load_json(raw):
    def object_pairs(pairs):
        result = dict(pairs)
        require(len(result) == len(pairs), "Duplicate JSON object key")
        return result

    def bad_number(_value):
        raise Rejected("JSON numbers must be finite")

    try:
        require(len(raw) <= MAX_BODY, "Envelope is too large")
        return json.loads(raw.decode("utf-8"), object_pairs_hook=object_pairs,
                          parse_constant=bad_number)
    except (UnicodeError, ValueError, RecursionError) as error:
        if isinstance(error, Rejected):
            raise
        raise Rejected(f"Invalid UTF-8 JSON: {error}") from error


def _ecmascript_number(value):
    if isinstance(value, int):
        require(abs(value) <= MAX_SAFE_INT, "Integer outside interoperable range")
        return str(value)

    require(math.isfinite(value), "JSON numbers must be finite")
    if value == 0:
        return "0"
    sign = "-" if value < 0 else ""
    mantissa, _, exponent = repr(abs(value)).partition("e")
    whole, _, fraction = mantissa.partition(".")
    digits = (whole + fraction).lstrip("0")
    scale = int(exponent or "0") - len(fraction)
    significant = digits.rstrip("0")
    scale += len(digits) - len(significant)
    point = len(significant) + scale
    if 0 < point <= 21:
        return sign + significant[:point].ljust(point, "0") + (
            "." + significant[point:] if point < len(significant) else "")
    if -6 < point <= 0:
        return sign + "0." + "0" * (-point) + significant
    tail = "." + significant[1:] if len(significant) > 1 else ""
    power = point - 1
    return f"{sign}{significant[0]}{tail}e{power:+d}"


def canonical(value):
    """Serialize the protocol's JSON values using RFC 8785 ordering and numbers."""
    if value is None or isinstance(value, bool):
        return json.dumps(value)
    if isinstance(value, (int, float)):
        return _ecmascript_number(value)
    if isinstance(value, str):
        value.encode("utf-8")
        return json.dumps(value, ensure_ascii=False)
    if isinstance(value, list):
        return "[" + ",".join(map(canonical, value)) + "]"
    keys = sorted(value, key=lambda key: key.encode("utf-16-be"))
    return "{" + ",".join(canonical(key) + ":" + canonical(value[key]) for key in keys) + "}"


def object_shape(value, fields):
    require(isinstance(value, dict) and value.keys() == set(fields),
            "Expected fields: " + ", ".join(fields))


def text(value):
    return isinstance(value, str) and bool(value.strip()) and len(value) <= 2048


def positive_int(value):
    return type(value) is int and 0 < value <= MAX_SAFE_INT


def _number(value, low, high):
    return value is None or (type(value) in (int, float) and low <= value <= high)


def uuid_string(value):
    if not isinstance(value, str):
        return False
    try:
        return str(uuid.UUID(value)) == value
    except ValueError:
        return False


def _valid_hash(value):
    return isinstance(value, str) and HASH.fullmatch(value) is not None


def validate_path(value):
    require(text(value), "Expected relative source path")
    for part in value.split("/"):
        require(part and part not in (".", "..") and not part.endswith((" ", "."))
                and not BAD_COMPONENT.search(part) and not DEVICE_NAME.match(part),
                f"Invalid Windows path component: {part!r}")


def path_key(value):
    return unicodedata.normalize("NFKC", value).casefold()


def validate(envelope, project_id, profiles, roots, hash_text):
    object_shape(envelope, ("protocol_major", "delivery_id", "sequence", "project_id",
                            "profile", "asset_id", "source_rev", "edit_rev", "source",
                            "desired_hash", "conversion_recipe", "placement", "material_bindings"))
    require(type(envelope["protocol_major"]) is int and envelope["protocol_major"] == 1,
            "Unsupported protocol")
    require(envelope["project_id"] == project_id, "Delivery targets a different project")
    require(uuid_string(envelope["delivery_id"]) and uuid_string(envelope["asset_id"]),
            "Expected lowercase UUID for delivery and asset IDs")
    require(all(positive_int(envelope[field]) for field in ("sequence", "source_rev", "edit_rev")),
            "Invalid sequence or revision")
    profile = envelope["profile"]
    object_shape(profile, ("id", "revision"))
    require(text(profile["id"]) and positive_int(profile["revision"]), "Invalid profile")
    require((profile["id"], profile["revision"]) in profiles, "Profile revision is unavailable")
    require(text(envelope["conversion_recipe"]), "Missing conversion recipe")

    source = envelope["source"]
    object_shape(source, ("root_id", "entrypoint", "files"))
    require(text(source["root_id"]) and source["root_id"] in roots, "Unpaired library root")
    validate_path(source["entrypoint"])
    require(source["entrypoint"].lower().endswith(".fbx"), "The bridge expects a static-mesh FBX")
    require(isinstance(source["files"], list) and 1 <= len(source["files"]) <= 1024,
            "Invalid file list size")
    seen = set()
    files = {}
    for file in source["files"]:
        object_shape(file, ("path", "role", "byte_length", "blake3"))
        validate_path(file["path"])
        key = path_key(file["path"])
        require(key not in seen, f"Duplicate source path: {file['path']}")
        seen.add(key)
        require(file["role"] in ("model", "texture", "dependency", "other"), "Invalid file role")
        require(type(file["byte_length"]) is int and 0 <= file["byte_length"] <= MAX_SAFE_INT,
                "Invalid file size")
        require(_valid_hash(file["blake3"]), "Invalid file BLAKE3 hash")
        files[file["path"]] = file
    require(files.get(source["entrypoint"], {}).get("role") == "model",
            "FBX entrypoint is absent from the file manifest")

    placement = envelope["placement"]
    object_shape(placement, ("area_ids", "spawn_weight", "max_slope_deg"))
    require(isinstance(placement["area_ids"], list) and len(placement["area_ids"]) <= 1024
            and all(map(text, placement["area_ids"])), "Invalid area ID list")
    require(_number(placement["spawn_weight"], 0, MAX_SAFE_INT), "Invalid spawn weight")
    require(_number(placement["max_slope_deg"], 0, 90), "Invalid slope")
    bindings = envelope["material_bindings"]
    require(isinstance(bindings, list) and len(bindings) <= 256, "Invalid material bindings")
    slots = set()
    for binding in bindings:
        object_shape(binding, ("slot", *CHANNELS))
        require(text(binding["slot"]), "Empty binding slot")
        slot = path_key(binding["slot"])
        require(slot not in slots, f"Duplicate material slot: {binding['slot']}")
        slots.add(slot)
        for channel in CHANNELS:
            path = binding[channel]
            if path is not None:
                validate_path(path)
                require(files.get(path, {}).get("role") == "texture",
                        f"Texture absent from manifest: {path}")

    require(_valid_hash(envelope["desired_hash"]), "Invalid desired BLAKE3 hash")
    try:
        desired_payload = canonical({key: envelope[key] for key in DESIRED_FIELDS})
        canonical(envelope)
    except UnicodeError as error:
        raise Rejected("JSON contains an invalid Unicode surrogate") from error
    require(hash_text(desired_payload) == envelope["desired_hash"], "Desired BLAKE3 hash mismatch")
    return envelope
