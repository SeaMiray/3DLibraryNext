PRAGMA foreign_keys=ON;
PRAGMA journal_mode=WAL;
BEGIN;
CREATE TABLE library(library_id TEXT PRIMARY KEY, catalog_generation INTEGER NOT NULL DEFAULT 0) STRICT;
CREATE TABLE category(id TEXT PRIMARY KEY, parent_id TEXT REFERENCES category, name TEXT NOT NULL) STRICT;
CREATE UNIQUE INDEX category_sibling ON category(ifnull(parent_id,''),name);
CREATE TABLE asset(asset_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, current_source_rev INTEGER NOT NULL,
 edit_rev INTEGER NOT NULL DEFAULT 1, category_id TEXT REFERENCES category, editorial_json TEXT NOT NULL CHECK(json_valid(editorial_json)),
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL, archived_at TEXT,
 FOREIGN KEY(asset_id,current_source_rev) REFERENCES source_revision(asset_id,source_rev) DEFERRABLE INITIALLY DEFERRED) STRICT;
CREATE TABLE origin(origin_id TEXT PRIMARY KEY, asset_id TEXT NOT NULL REFERENCES asset, watch_root_id TEXT NOT NULL,
 producer_key TEXT, relative_bundle_path TEXT NOT NULL, UNIQUE(watch_root_id,producer_key), UNIQUE(watch_root_id,relative_bundle_path)) STRICT;
CREATE TABLE source_revision(asset_id TEXT NOT NULL REFERENCES asset, source_rev INTEGER NOT NULL CHECK(source_rev>0),
 bundle_hash TEXT NOT NULL, entrypoint TEXT NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY(asset_id,source_rev)) STRICT;
CREATE TABLE source_file(asset_id TEXT NOT NULL, source_rev INTEGER NOT NULL, relative_path TEXT NOT NULL,
 role TEXT NOT NULL, byte_length INTEGER NOT NULL CHECK(byte_length>=0), blake3 TEXT NOT NULL, PRIMARY KEY(asset_id,source_rev,relative_path),
 FOREIGN KEY(asset_id,source_rev) REFERENCES source_revision) STRICT;
CREATE TABLE analysis(asset_id TEXT NOT NULL, source_rev INTEGER NOT NULL, analyzer_version TEXT NOT NULL,
 status TEXT NOT NULL, metrics_json TEXT NOT NULL CHECK(json_valid(metrics_json)), diagnostics_json TEXT NOT NULL CHECK(json_valid(diagnostics_json)),
 height_cm REAL GENERATED ALWAYS AS (json_extract(metrics_json,'$.size_cm[2]')) VIRTUAL,
 triangles INTEGER GENERATED ALWAYS AS (json_extract(metrics_json,'$.triangles')) VIRTUAL,
 PRIMARY KEY(asset_id,source_rev,analyzer_version), FOREIGN KEY(asset_id,source_rev) REFERENCES source_revision) STRICT;
CREATE INDEX analysis_height ON analysis(height_cm);
CREATE INDEX analysis_triangles ON analysis(triangles);
CREATE TABLE tag(id TEXT PRIMARY KEY, name TEXT NOT NULL, normalized TEXT NOT NULL UNIQUE) STRICT;
CREATE TABLE asset_tag(asset_id TEXT NOT NULL REFERENCES asset, tag_id TEXT NOT NULL REFERENCES tag, PRIMARY KEY(asset_id,tag_id)) STRICT;
CREATE VIRTUAL TABLE asset_search USING fts5(asset_id UNINDEXED, name, category, tags, uses, note, tokenize='trigram');
CREATE TABLE artifact(artifact_key TEXT PRIMARY KEY, asset_id TEXT NOT NULL, source_rev INTEGER NOT NULL,
 kind TEXT NOT NULL CHECK(kind IN ('poster','sheet')), recipe_hash TEXT NOT NULL, relative_path TEXT NOT NULL, byte_length INTEGER NOT NULL,
 content_hash TEXT NOT NULL, UNIQUE(asset_id,source_rev,kind,recipe_hash), FOREIGN KEY(asset_id,source_rev) REFERENCES source_revision) STRICT;
CREATE TABLE job(job_id TEXT PRIMARY KEY, kind TEXT NOT NULL, dedupe_key TEXT NOT NULL UNIQUE, input_json TEXT NOT NULL CHECK(json_valid(input_json)),
 state TEXT NOT NULL CHECK(state IN ('queued','running','retry_wait','blocked','failed','succeeded','cancelled')),
 attempt INTEGER NOT NULL DEFAULT 0, next_run_at INTEGER NOT NULL, lease_until INTEGER, lease_token TEXT, error_json TEXT) STRICT;
CREATE INDEX job_ready ON job(state,next_run_at);
CREATE TABLE ue_target(project_id TEXT NOT NULL, profile_id TEXT NOT NULL, profile_rev INTEGER NOT NULL, profile_json TEXT NOT NULL CHECK(json_valid(profile_json)),
 PRIMARY KEY(project_id,profile_id,profile_rev)) STRICT;
CREATE TABLE ue_delivery(delivery_id TEXT PRIMARY KEY, asset_id TEXT NOT NULL, source_rev INTEGER NOT NULL, project_id TEXT NOT NULL,
 profile_id TEXT NOT NULL, profile_rev INTEGER NOT NULL, desired_hash TEXT NOT NULL, payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
 sequence INTEGER NOT NULL CHECK(sequence>0), state TEXT NOT NULL, receipt_json TEXT, UNIQUE(asset_id,project_id,profile_id,sequence),
 FOREIGN KEY(asset_id,source_rev) REFERENCES source_revision, FOREIGN KEY(project_id,profile_id,profile_rev) REFERENCES ue_target) STRICT;
PRAGMA user_version=1;
COMMIT;
