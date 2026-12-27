//! Gives the program a name that changes with its source, and with nothing else. A version
//! number does not tell whether the server that answers is the one that was just built.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

fn main() -> io::Result<()> {
    let crates = Path::new("..");
    let mut files = Vec::new();
    collect(crates, &mut files)?;
    files.sort();
    let mut content = Vec::new();
    for file in &files {
        content.extend(file.to_string_lossy().bytes());
        content.extend(fs::read(file)?);
    }
    let build = &ml_protocol::sha256::hex(content)[..12];
    println!("cargo::rerun-if-changed={}", crates.display());
    println!("cargo::rustc-env=MINILOOP_BUILD={build}");
    Ok(())
}

/// The sources below a directory.
fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, files)?;
        } else if !path.ends_with(".DS_Store") {
            files.push(path);
        }
    }
    Ok(())
}
