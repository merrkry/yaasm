use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "yaasm", version, about)]
pub struct Cli {
    #[arg(long, global = true, requires = "data_dir")]
    pub config_dir: Option<PathBuf>,

    #[arg(long, global = true, requires = "config_dir")]
    pub data_dir: Option<PathBuf>,

    #[arg(long, global = true, default_value_t = 4, value_parser = clap::value_parser!(u16).range(1..))]
    pub jobs: u16,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    Deploy {
        #[arg(long, conflicts_with = "bundles")]
        locked: bool,
        /// Deploy strictly offline from one or more previously built remote bundles.
        #[arg(long = "bundle", value_name = "BUNDLE")]
        bundles: Vec<PathBuf>,
    },
    /// Update remote sources and the lockfile without deploying skills.
    Update { sources: Vec<String> },
    /// Build a portable remote bundle from the current lockfile.
    Bundle {
        /// Publish to a new directory. The lockfile is never changed.
        #[arg(long)]
        output: PathBuf,
        /// Supply a pre-fetched directory tree for a named source (`<name>=<dir>`).
        #[arg(
            long = "source-tree",
            value_name = "NAME=DIR",
            value_parser = parse_source_tree
        )]
        source_trees: Vec<SourceTreeArg>,
        /// Include only the named remote source(s) (defaults to all remote sources).
        #[arg(long = "source", value_name = "NAME")]
        sources: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceTreeArg {
    pub name: String,
    pub path: PathBuf,
}

fn parse_source_tree(raw: &str) -> Result<SourceTreeArg, String> {
    let Some((name, path)) = raw.split_once('=') else {
        return Err("expected `<name>=<dir>`".to_owned());
    };
    if name.is_empty() || path.is_empty() {
        return Err("expected `<name>=<dir>`".to_owned());
    }
    Ok(SourceTreeArg {
        name: name.to_owned(),
        path: PathBuf::from(path),
    })
}
