use anyhow::{bail, Context, Result};
use library_core::{Filters, Library};
use serde::Serialize;
use serde_json::Value;
use std::{
    env,
    path::{Path, PathBuf},
    sync::Arc,
};

fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "help" | "--help" | "-h") {
        println!("3dlib <library> scan|import <paths...>|run-jobs|list [query]|get <id>|patch <id> <edit-rev> <json-file>|jobs|retry <job-id>|cancel <job-id>|blender <exe>|codec <webp|avif>|engine <auto|eevee|cycles_cpu>|unit <id> <cm>|backup <directory>|verify|seal-inbox <folder> <entrypoint> <producer-id>");
        return Ok(());
    }
    let arg = |index| {
        args.get(index)
            .map(String::as_str)
            .context("引数が不足しています。3dlib --help を参照してください")
    };
    let command = arg(1)?;
    let path = Path::new(arg(0)?);
    if command == "seal-inbox" {
        return output(library_core::seal_inbox_bundle(
            path,
            arg(2)?,
            arg(3)?,
            arg(4)?,
        )?);
    }
    if command == "verify" {
        Library::verify_backup(path, |_| {})?;
        println!("ok");
        return Ok(());
    }
    let library = Library::open(path, Arc::new(|| {}))?;
    match command {
        "scan" => output(library.scan()?),
        "import" => {
            arg(2)?;
            let paths = args[2..]
                .iter()
                .map(std::path::absolute)
                .collect::<std::io::Result<Vec<_>>>()?;
            output(library.import_paths(&paths)?)
        }
        "run-jobs" => {
            while library.run_one()? {}
            output(library.list_jobs()?)
        }
        "list" => output(library.search(
            Filters {
                query: args.get(2).cloned().unwrap_or_default(),
                ..Filters::default()
            },
            "name",
            None,
            200,
        )?),
        "get" => output(library.detail(arg(2)?)?),
        "patch" => {
            let changes: Value = serde_json::from_slice(&std::fs::read(arg(4)?)?)?;
            output(library.patch_editorial(arg(2)?, arg(3)?.parse()?, changes)?)
        }
        "jobs" => output(library.list_jobs()?),
        "retry" => library.retry_job(arg(2)?),
        "cancel" => library.cancel_job(arg(2)?),
        "blender" | "codec" | "engine" => {
            let mut settings = library.settings();
            match command {
                "blender" => settings.blender_path = Some(PathBuf::from(arg(2)?).canonicalize()?),
                "codec" => settings.codec = Some(arg(2)?.into()),
                _ => {
                    settings.preview_engine = serde_json::from_value(Value::String(arg(2)?.into()))
                        .context("撮影方式は auto、eevee、cycles_cpu のいずれかです")?
                }
            }
            library.set_settings(settings)
        }
        "unit" => library.set_unit_scale(arg(2)?, arg(3)?.parse()?),
        "backup" => library.backup(std::path::absolute(arg(2)?)?.as_path()),
        _ => bail!("不明なコマンド: {command}"),
    }
}

fn output(value: impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}
