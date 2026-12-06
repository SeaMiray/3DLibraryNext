use crate::Library;
use anyhow::{Context, Result};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::{json, Value};
use std::fs;

const COLUMNS: [&str; 10] = [
    "asset_id",
    "display_name",
    "category_path",
    "tags",
    "uses",
    "size_cm",
    "triangles",
    "source_rev",
    "edit_rev",
    "meta_path",
];

impl Library {
    pub(crate) fn export_catalog(&self) -> Result<()> {
        let _publisher = self.export_lock.lock().expect("catalog lock");
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let generation: i64 =
            tx.query_row("SELECT catalog_generation FROM library", [], |r| r.get(0))?;
        let mut statement =
            tx.prepare("SELECT asset_id FROM asset WHERE archived_at IS NULL ORDER BY asset_id")?;
        let assets = statement
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        let mut rows = Vec::with_capacity(assets.len());
        let mut csv = csv::Writer::from_writer(Vec::new());
        csv.write_record(COLUMNS)?;
        let mut md = format!("# アセットカタログ\n\n世代 {generation} / {} 件\n\n| アセット | カテゴリ | 用途 | 寸法 cm |\n|---|---|---|---|\n",assets.len());
        for asset in &assets {
            let detail = self.detail_in(&tx, asset)?;
            let summary = detail.summary;
            let meta = detail.meta;
            let meta_path = format!("assets/{asset}/asset_meta.json");
            crate::publish(
                &self.root.join(&meta_path),
                &serde_json::to_vec_pretty(&meta)?,
            )?;
            let row = json!({
                "asset_id":asset, "display_name":summary.display_name, "category_path":summary.category_path,
                "tags":summary.tags, "uses":meta["editorial"]["uses"], "size_cm":summary.size_cm,
                "triangles":summary.triangles, "source_rev":summary.source_rev, "edit_rev":summary.edit_rev,
                "meta_path":meta_path
            });
            let fields: Vec<String> = COLUMNS
                .iter()
                .map(|key| match &row[*key] {
                    Value::Null => String::new(),
                    Value::String(text) => text.clone(),
                    value => value.to_string(),
                })
                .collect();
            csv.write_record(&fields)?;
            let uses = row["uses"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("、");
            let size = summary
                .size_cm
                .map(|values| values.map(|v| format!("{v:.2}")).join(" × "))
                .unwrap_or_default();
            let link = meta_path
                .split('/')
                .map(|segment| utf8_percent_encode(segment, NON_ALPHANUMERIC).to_string())
                .collect::<Vec<_>>()
                .join("/");
            md.push_str(&format!(
                "| [{}](../../{}) | {} | {} | {} |\n",
                md_text(&summary.display_name),
                link,
                md_text(&summary.category_path.join(" / ")),
                md_text(&uses),
                size
            ));
            rows.push(row);
        }
        tx.commit()?;
        let catalog = serde_json::to_vec_pretty(
            &json!({"schema_version":1, "library_id":self.library_id, "generation":generation, "assets":rows}),
        )?;
        let csv = csv.into_inner().context("CSVの確定に失敗しました")?;
        let exports = [
            ("catalog.json", catalog.as_slice()),
            ("catalog.csv", csv.as_slice()),
            ("catalog.md", md.as_bytes()),
        ];
        let relative = format!("catalogs/{generation}");
        let published = self.root.join(&relative);
        if !published.exists() {
            let temp = tempfile::Builder::new()
                .prefix("catalog-")
                .tempdir_in(self.root.join("catalogs"))?;
            for (name, content) in exports {
                crate::publish(&temp.path().join(name), content)?;
            }
            fs::rename(temp.path(), &published)?;
        }
        crate::publish(
            &self.root.join("catalog.current.json"),
            &serde_json::to_vec(&json!({"generation":generation,"directory":relative}))?,
        )?;
        for (name, content) in exports {
            if name == "catalog.md" {
                let root_md = md.replace("](../../assets/", "](assets/");
                crate::publish(&self.root.join(name), root_md.as_bytes())?;
            } else {
                crate::publish(&self.root.join(name), content)?;
            }
        }
        Ok(())
    }
}

fn md_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\\', "&#92;")
        .replace('|', "&#124;")
        .replace(['\r', '\n'], " ")
        .replace('[', "&#91;")
        .replace(']', "&#93;")
        .replace('`', "&#96;")
        .replace('*', "&#42;")
        .replace('_', "&#95;")
}
