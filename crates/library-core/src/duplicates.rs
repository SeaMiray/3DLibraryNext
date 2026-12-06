use crate::{ExactSource, Library};
use rusqlite::params;
use serde::{Deserialize, Serialize};

const PAGE_SIZE: usize = 24;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub source: ExactSource,
    pub name: String,
    pub active_count: i64,
    pub archived_count: i64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateCursor {
    pub name: String,
    pub source: ExactSource,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicatePage {
    pub groups: Vec<DuplicateGroup>,
    pub next_cursor: Option<DuplicateCursor>,
}

impl Library {
    pub fn duplicate_groups(
        &self,
        include_archived: bool,
        after: Option<&DuplicateCursor>,
    ) -> anyhow::Result<DuplicatePage> {
        let db = self.db()?;
        let mut statement = db.prepare(
            "WITH grouped AS (
                SELECT r.bundle_hash,r.entrypoint,
                       coalesce(min(a.display_name) FILTER (WHERE a.archived_at IS NULL),min(a.display_name)) AS name,
                       sum(a.archived_at IS NULL) AS active_count,
                       sum(a.archived_at IS NOT NULL) AS archived_count
                FROM asset a JOIN source_revision r ON r.asset_id=a.asset_id AND r.source_rev=a.current_source_rev
                GROUP BY r.bundle_hash,r.entrypoint
                HAVING count(*)>1 AND (?1 OR sum(a.archived_at IS NULL)>1)
             )
             SELECT bundle_hash,entrypoint,name,active_count,archived_count FROM grouped
             WHERE ?2 IS NULL OR (name COLLATE NOCASE,bundle_hash,entrypoint)>(?2 COLLATE NOCASE,?3,?4)
             ORDER BY name COLLATE NOCASE,bundle_hash,entrypoint LIMIT ?5",
        )?;
        let rows = statement.query_map(
            params![
                include_archived,
                after.map(|c| c.name.as_str()),
                after.map(|c| c.source.bundle_hash.as_str()),
                after.map(|c| c.source.entrypoint.as_str()),
                PAGE_SIZE as i64 + 1
            ],
            |r| {
                Ok(DuplicateGroup {
                    source: ExactSource {
                        bundle_hash: r.get(0)?,
                        entrypoint: r.get(1)?,
                    },
                    name: r.get(2)?,
                    active_count: r.get(3)?,
                    archived_count: r.get(4)?,
                })
            },
        )?;
        let mut groups = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let next_cursor = if groups.len() > PAGE_SIZE {
            groups.pop();
            groups.last().map(|group| DuplicateCursor {
                name: group.name.clone(),
                source: group.source.clone(),
            })
        } else {
            None
        };
        Ok(DuplicatePage {
            groups,
            next_cursor,
        })
    }
}
