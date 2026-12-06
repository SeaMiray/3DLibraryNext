use crate::{
    domain::{id, normalize, Filters},
    store::clean_label,
    Library,
};
use anyhow::{ensure, Result};
use rusqlite::{params, TransactionBehavior};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct SearchPreset {
    pub id: String,
    pub name: String,
    pub filters: Filters,
    pub sort: String,
}

impl Library {
    pub fn search_presets(&self) -> Result<Vec<SearchPreset>> {
        let db = self.db()?;
        let mut statement =
            db.prepare("SELECT id,name,filter_json,sort FROM search_preset ORDER BY name_key,id")?;
        let rows = statement.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        rows.map(|row| {
            let (id, name, filters, sort) = row?;
            Ok(SearchPreset {
                id,
                name,
                filters: serde_json::from_str(&filters)?,
                sort,
            })
        })
        .collect()
    }

    pub fn save_search_preset(
        &self,
        key: Option<&str>,
        name: &str,
        mut filters: Filters,
        sort: &str,
    ) -> Result<SearchPreset> {
        let name = clean_label(name)?;
        let name_key = normalize(&name);
        ensure!(
            matches!(sort, "name" | "updated"),
            "並べ替え条件が正しくありません"
        );
        validate_ranges(&filters)?;
        filters.query = filters.query.trim().to_owned();
        filters.tags.retain(|tag| !tag.trim().is_empty());
        for tag in &mut filters.tags {
            *tag = tag.trim().to_owned();
        }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(category_id) = &filters.category_id {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM category WHERE id=?)",
                [category_id],
                |r| r.get(0),
            )?;
            ensure!(exists, "保存するカテゴリが見つかりません");
        }
        let duplicate: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM search_preset WHERE name_key=?1 AND (?2 IS NULL OR id<>?2))",
            params![name_key,key], |r| r.get(0),
        )?;
        ensure!(!duplicate, "同じ名前の検索プリセットがあります");
        let json = serde_json::to_string(&filters)?;
        let key = if let Some(key) = key {
            let changed = tx.execute(
                "UPDATE search_preset SET name=?,name_key=?,filter_json=?,sort=? WHERE id=?",
                params![name, name_key, json, sort, key],
            )?;
            ensure!(changed == 1, "検索プリセットが見つかりません");
            key.to_owned()
        } else {
            let key = id();
            tx.execute(
                "INSERT INTO search_preset(id,name,name_key,filter_json,sort) VALUES (?,?,?,?,?)",
                params![key, name, name_key, json, sort],
            )?;
            key
        };
        tx.commit()?;
        Ok(SearchPreset {
            id: key,
            name,
            filters,
            sort: sort.to_owned(),
        })
    }

    pub fn delete_search_preset(&self, key: &str) -> Result<()> {
        let changed = self
            .db()?
            .execute("DELETE FROM search_preset WHERE id=?", [key])?;
        ensure!(changed == 1, "検索プリセットが見つかりません");
        Ok(())
    }
}

pub(crate) fn validate_ranges(filters: &Filters) -> Result<()> {
    for (label, min, max) in [
        ("幅", filters.min_width_cm, filters.max_width_cm),
        ("奥行", filters.min_depth_cm, filters.max_depth_cm),
        ("高さ", filters.min_height_cm, filters.max_height_cm),
    ] {
        ensure!(
            [min, max]
                .into_iter()
                .flatten()
                .all(|v| v.is_finite() && v >= 0.0),
            "{label}は0以上の数値で指定してください"
        );
        ensure!(
            min.zip(max).is_none_or(|(min, max)| min <= max),
            "{label}の最小値が最大値を超えています"
        );
    }
    let triangles = [filters.min_triangles, filters.max_triangles];
    ensure!(
        triangles
            .into_iter()
            .flatten()
            .all(|v| i64::try_from(v).is_ok()),
        "三角形数の指定が大きすぎます"
    );
    ensure!(
        filters
            .min_triangles
            .zip(filters.max_triangles)
            .is_none_or(|(min, max)| min <= max),
        "三角形数の最小値が最大値を超えています"
    );
    Ok(())
}
