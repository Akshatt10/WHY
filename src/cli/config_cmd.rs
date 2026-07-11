use anyhow::Result;
use colored::*;
use std::path::Path;

use crate::git::GitRepo;
use crate::store::Store;

/// Execute `why config [key] [value]`.
pub fn run(path: &Path, key: Option<&str>, value: Option<&str>) -> Result<()> {
    let git_repo = GitRepo::open(path)?;
    let workdir = git_repo.workdir()?;
    let why_dir = workdir.join(".why");
    let db_path = why_dir.join("store.db");

    if !why_dir.exists() {
        eprintln!(
            "{} Not initialized. Run `why init` first.",
            "✗".red().bold()
        );
        std::process::exit(1);
    }

    let store = Store::open(&db_path)?;

    match (key, value) {
        // Set a value
        (Some(k), Some(v)) => {
            store.set_config(k, v)?;
            println!(
                "  {} {} = {}",
                "✓".green().bold(),
                k.bold(),
                v.cyan()
            );
        }
        // Get a value
        (Some(k), None) => {
            match store.get_config(k)? {
                Some(v) => println!("  {} = {}", k.bold(), v.cyan()),
                None => println!(
                    "  {} Key '{}' not set",
                    "⚠".yellow().bold(),
                    k
                ),
            }
        }
        // List all config
        (None, _) => {
            let all = store.get_all_config()?;
            if all.is_empty() {
                println!(
                    "  {} No configuration set",
                    "⚠".yellow().bold()
                );
            } else {
                println!();
                println!("{}", "  Configuration".bold().underline());
                println!();
                let mut keys: Vec<&String> = all.keys().collect();
                keys.sort();
                for k in keys {
                    println!("  {} = {}", k.bold(), all[k].cyan());
                }
                println!();
            }
        }
    }

    Ok(())
}
