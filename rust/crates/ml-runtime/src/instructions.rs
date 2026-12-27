//! Finding the files in which a checkout says how to work in it.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use ml_context::instructions::{InstructionFile, LOOKAHEAD, combine};
use ml_protocol::Secrets;

use crate::paths::resolve;

/// The names in one directory, of which the first that exists counts.
const NAMES: [&str; 2] = ["AGENTS.override.md", "AGENTS.md"];

/// The masked text of the files that apply to `workspace`, at most `max_bytes` of them.
pub(crate) fn load(
    workspace: &Path,
    roots: &[PathBuf],
    max_bytes: usize,
    secrets: &Secrets,
) -> String {
    if max_bytes == 0 {
        return String::new();
    }
    let directories = directories(workspace, roots);
    let Some(project) = directories.first() else {
        return String::new();
    };
    let files: Vec<InstructionFile> = directories
        .iter()
        .filter_map(|directory| select(directory, project))
        .map(|path| InstructionFile {
            name: path
                .strip_prefix(project)
                .unwrap_or(&path)
                .display()
                .to_string(),
            bytes: read(&path, max_bytes + 1 + LOOKAHEAD).ok(),
        })
        .collect();
    secrets
        .mask(&combine(&files, max_bytes, secrets))
        .into_inner()
}

/// From the root of the project down to the workspace, without leaving the directories
/// that sessions may be bound to.
fn directories(workspace: &Path, roots: &[PathBuf]) -> Vec<PathBuf> {
    let workspace = resolve(workspace);
    let ceiling = roots
        .iter()
        .filter(|root| workspace.starts_with(root))
        .max_by_key(|root| root.components().count());
    let Some(ceiling) = ceiling else {
        return Vec::new();
    };
    let mut chain: Vec<PathBuf> = workspace
        .ancestors()
        .take_while(|directory| directory.starts_with(ceiling))
        .map(Path::to_owned)
        .collect();
    let project = chain
        .iter()
        .position(|directory| directory.join(".git").exists());
    chain.truncate(project.unwrap_or(0) + 1);
    chain.reverse();
    chain
}

/// The file of one directory. A link must not lead out of the project, and a directory, a
/// device or a pipe is no file to read.
fn select(directory: &Path, project: &Path) -> Option<PathBuf> {
    NAMES
        .iter()
        .map(|name| directory.join(name))
        .find(|path| path.is_file() && resolve(path).starts_with(project))
}

fn read(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}
