//! Host-pinned, read-only ast-outline adapter. Only private source snapshots are
//! passed to the binary, including for directory queries and basename globs.
use super::*;
use ml_exec::ResourceDir;
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    process::Command,
    time::Instant,
};

const HOME: &str = "homepage: https://github.com/ast-outline/ast-outline";
const MIB: usize = 1024 * 1024;

fn executable(path: &Path) -> Result<String> {
    let parent = path.parent().ok_or("invalid ast-outline binary")?;
    let file = ResourceDir::open(parent, false)
        .and_then(|p| p.reader(path.file_name().ok_or(io::ErrorKind::InvalidInput)?))
        .map_err(|_| "ast-outline must be a regular file")?;
    let metadata = file
        .metadata()
        .map_err(|_| "unreadable ast-outline binary")?;
    let access = metadata.permissions().mode();
    if access & 0o111 == 0 || access & 0o022 != 0 {
        return Err("unsafe ast-outline executable permissions".into());
    }
    let mut bytes = Vec::new();
    file.take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "unreadable ast-outline binary")?;
    if bytes.len() > 64 * MIB {
        return Err("ast-outline executable exceeds 64 MiB".into());
    }
    Ok(sha256::hex(bytes))
}

pub(super) fn pin(settings: &Settings, options: &mut Options) -> Result<()> {
    let Some(configured) = &options.ast_binary else {
        return Ok(());
    };
    if !configured.is_absolute() {
        return Err("ast-outline requires an absolute executable path".into());
    }
    let binary = configured
        .canonicalize()
        .map_err(|_| "ast-outline not found")?;
    if binary.starts_with(&settings.workspace_root)
        || settings
            .bindable_roots
            .iter()
            .any(|root| binary.starts_with(root))
    {
        return Err("ast-outline must be outside workspace roots".into());
    }
    if options.ast_timeout.is_zero()
        || options.ast_timeout > Duration::from_secs(120)
        || !(1..=16 * MIB).contains(&options.ast_max_bytes)
    {
        return Err("invalid AST timeout or output limit".into());
    }
    let sha = executable(&binary)?;
    if options
        .ast_sha256
        .as_ref()
        .is_some_and(|hash| !hash.eq_ignore_ascii_case(&sha))
    {
        return Err("ast-outline SHA-256 mismatch".into());
    }
    options.ast_binary = Some(binary);
    options.ast_sha256 = Some(sha);
    Ok(())
}

pub(super) fn specs() -> Vec<ToolSpec> {
    let list = || object! {"type"=>"array","items"=>object!{"type"=>"string"},"maxItems"=>64};
    let flag = || object! {"type"=>"boolean"};
    let enumeration = |values: &[&str]| object! {"type"=>"string","enum"=>values.iter().copied().collect::<Json>()};
    let tool = |name: &str, desc: &str, cap: &str, props: Object, keys: &[&str]| {
        ToolSpec::new(name,desc,object!{
        "type"=>"object","properties"=>props,"required"=>keys.iter().copied().collect::<Json>(),"additionalProperties"=>false
    }).risk(Risk::Read).parallel().capability(cap)
    };
    vec![
        tool(
            "repo_map",
            "Map supported workspace source files with ast-outline digest.",
            "repo.semantic_outline",
            object! {"paths"=>list(),"density"=>enumeration(&["names","compact","default","wide"]),"include_imports"=>flag()},
            &["paths"],
        ),
        tool(
            "file_outline",
            "Inspect signatures and line ranges in workspace source files.",
            "repo.semantic_outline",
            object! {"paths"=>list(),"view"=>enumeration(&["full","public","minimal"]),"include_imports"=>flag()},
            &["paths"],
        ),
        tool(
            "show_symbol",
            "Show exact source or signatures for named symbols in one file.",
            "repo.symbol",
            object! {"path_or_glob"=>object!{"type"=>"string"},"symbols"=>list(),"signature_only"=>flag()},
            &["path_or_glob", "symbols"],
        ),
        tool(
            "symbol_references",
            "Find calls, definitions, references, or imports by scope.",
            "repo.references",
            object! {"patterns"=>list(),"paths"=>list(),"kinds"=>list(),"max_per_file"=>object!{"type"=>"integer"}},
            &["patterns", "paths"],
        ),
    ]
}

fn path(text: &str) -> Result<PathBuf> {
    if text.len() > 2048 || text.trim().is_empty() || text.chars().any(char::is_control) {
        return Err("invalid AST path".into());
    }
    let mut out = PathBuf::new();
    for part in Path::new(text).components() {
        match part {
            Component::Normal(name) if !name.as_encoded_bytes().starts_with(b".") => out.push(name),
            Component::CurDir => (),
            _ => return Err("AST requires non-hidden workspace-relative paths".into()),
        }
    }
    Ok(out)
}

fn supported(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|s| s.to_str()),
        Some(
            "c" | "cc"
                | "cs"
                | "cpp"
                | "cxx"
                | "h"
                | "hpp"
                | "hh"
                | "py"
                | "pyi"
                | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "java"
                | "kt"
                | "kts"
                | "scala"
                | "sc"
                | "go"
                | "rs"
                | "php"
                | "phtml"
                | "rb"
                | "rake"
                | "gemspec"
                | "css"
                | "scss"
                | "sql"
                | "md"
                | "yaml"
                | "yml"
                | "swift"
                | "vue"
        )
    )
}

struct Snapshot<'a> {
    ignored: ignore::Ignore,
    inspected: usize,
    root: &'a Path,
    copy: PathBuf,
    bytes: usize,
    entries: usize,
    deadline: Instant,
    cancel: &'a CancelToken,
}

impl Drop for Snapshot<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.copy);
    }
}

impl Snapshot<'_> {
    fn time(&self) -> Result<Duration> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || self.cancel.is_cancelled() {
            return Err("AST query timed out or cancelled".into());
        }
        Ok(remaining)
    }
    fn freeze(&mut self, relative: &Path) -> Result<()> {
        self.time()?;
        self.entries += 1;
        if self.entries > 20_000 || relative.components().count() > 64 {
            return Err("AST snapshot has too many entries".into());
        }
        let source = self.root.join(relative);
        let destination = self.copy.join(relative);
        if destination.is_file() {
            return Ok(());
        }
        if ResourceDir::open(&source, false).is_ok() {
            fs::create_dir_all(&destination).map_err(|_| "cannot create AST snapshot directory")?;
            for entry in fs::read_dir(source).map_err(|_| "cannot read AST directory")? {
                self.inspected += 1;
                self.time()?;
                if self.inspected > 50_000 {
                    return Err("AST entry budget reached".into());
                }
                let e = entry.map_err(|_| "cannot inspect AST source")?;
                let name = e.file_name();
                let Some(text) = name.to_str() else {
                    continue;
                };
                if text.starts_with('.')
                    || text.chars().any(char::is_control)
                    || matches!(
                        text,
                        "target"
                            | "node_modules"
                            | "venv"
                            | "__pycache__"
                            | "vendor"
                            | "build"
                            | "dist"
                    )
                {
                    continue;
                }
                let kind = e.file_type().map_err(|_| "cannot inspect AST entry")?;
                let next = relative.join(text);
                if (kind.is_dir() || kind.is_file() && supported(&next))
                    && !self.ignored.blocked(self.root, &next, kind.is_dir())?
                {
                    self.freeze(&next)?;
                }
            }
            return Ok(());
        }
        if !supported(relative) {
            return Err("unsupported AST source type".into());
        }
        let dir = source.parent().ok_or("invalid source path")?;
        let file = ResourceDir::open(dir, false)
            .and_then(|d| d.reader(relative.file_name().ok_or(io::ErrorKind::InvalidInput)?))
            .map_err(|_| "AST path must be a regular workspace file without links")?;
        let mut bytes = Vec::new();
        file.take((64 * MIB - self.bytes + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| "cannot read AST source")?;
        self.bytes += bytes.len();
        if self.bytes > 64 * MIB {
            return Err("AST snapshot exceeds 64 MiB".into());
        }
        let out = ResourceDir::open(destination.parent().ok_or("invalid target")?, true)
            .map_err(|_| "cannot create AST snapshot")?;
        out.write(relative.file_name().ok_or("invalid target")?, &bytes, true)
            .map_err(|_| "cannot freeze AST source".into())
    }

    fn execute(&self, options: &Options, args: &[String]) -> Result<String> {
        let binary = options.ast_binary.as_ref().ok_or("AST disabled")?;
        if binary.starts_with(self.root) || Some(executable(binary)?) != options.ast_sha256 {
            return Err("unsafe or changed AST binary".into());
        }
        let mut command = Command::new(binary);
        command
            .args(args)
            .current_dir(&self.copy)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("PYTHONSAFEPATH", "1")
            .env("PYTHONUTF8", "1");
        ml_exec::run_program(command, self.time()?, options.ast_max_bytes, self.cancel)
    }
}

fn values(input: &Object, key: &str) -> Result<Vec<String>> {
    let fields = strings(input, key)?;
    if !(1..=64).contains(&fields.len())
        || fields
            .iter()
            .any(|v| v.len() > 2048 || v.trim().is_empty() || v.chars().any(char::is_control))
    {
        return Err(format!("invalid {key}"));
    }
    Ok(fields)
}

pub(super) fn query(
    options: &Options,
    root: &Path,
    op: &str,
    input: &Object,
    cancel: &CancelToken,
) -> Result<Object> {
    let temp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| "AST temporary directory unavailable")?;
    if temp.starts_with(root) {
        return Err("AST snapshot must be outside workspace".into());
    }
    let copy = temp.join(format!("ml-ast-{}", ids::random_hex(16)));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&copy)
        .map_err(|_| "cannot create private AST snapshot")?;
    let mut snap = Snapshot {
        ignored: ignore::Ignore::default(),
        inspected: 0,
        root,
        copy,
        bytes: 0,
        entries: 0,
        deadline: Instant::now() + options.ast_timeout,
        cancel,
    };
    let probe = snap.execute(options, &["--version".into()])?;
    let version = probe
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("ast-outline "))
        .unwrap_or("");
    let json = version.starts_with("1.9.");
    if !probe.lines().any(|line| line == HOME) || !(json || version == "0.8.9") {
        return Ok(object! {"status"=>"incompatible","operation"=>op,"version"=>version});
    }
    let (verb, paths) = match op {
        "show_symbol" => ("show", vec![string(input, "path_or_glob")?.to_owned()]),
        "file_outline" => ("outline", values(input, "paths")?),
        "repo_map" => ("digest", values(input, "paths")?),
        "symbol_references" => ("grep", values(input, "paths")?),
        _ => return Err("unknown AST operation".into()),
    };
    let flag = |key: &str| input.get(key).and_then(Json::as_bool) == Some(true);
    let mut args = vec![verb.to_owned()];
    if json {
        args.push("--json".into());
    }
    if matches!(verb, "digest" | "outline") && flag("include_imports") {
        args.push("--imports".into());
    }
    match verb {
        "digest" => match input.str("density").unwrap_or("default") {
            d @ ("default" | "compact" | "wide" | "names") => args.push(format!("--format={d}")),
            _ => return Err("invalid density".into()),
        },
        "outline" => match input.str("view").unwrap_or("full") {
            "full" => (),
            "public" => args.push("--no-private".into()),
            "minimal" => args.extend(
                ["--no-private", "--no-fields", "--no-docs", "--no-attrs"].map(str::to_owned),
            ),
            _ => return Err("invalid view".into()),
        },
        "show" if flag("signature_only") => args.push("--signature".into()),
        "grep" => {
            if input.contains_key("kinds") {
                let kinds = strings(input, "kinds")?;
                if kinds.len() > 6
                    || !kinds.iter().all(|k| {
                        matches!(
                            k.as_str(),
                            "def" | "ref" | "call" | "import" | "comment" | "string"
                        )
                    })
                {
                    return Err("invalid reference kinds".into());
                }
                if !kinds.is_empty() {
                    args.push(format!("--kind={}", kinds.join(",")));
                }
            }
            if input.contains_key("max_per_file") {
                args.push(format!(
                    "--max-count={}",
                    number(input, "max_per_file", 1, 10000)?
                ));
            }
            for pattern in values(input, "patterns")? {
                args.push(format!("--expression={pattern}"));
            }
        }
        _ => (),
    }
    args.push("--".into());
    for p in paths {
        let mut relative = path(&p)?;
        if p.contains(['*', '?', '[']) {
            let parent = relative.parent().ok_or("expected basename glob")?;
            let pattern = relative
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("invalid basename glob")?;
            if verb != "show" || p.contains("**") || parent.to_string_lossy().contains(['*', '?']) {
                return Err("only nonrecursive show_symbol basename * and ? are supported".into());
            }
            let folder = root.join(parent);
            let _pin = ResourceDir::open(&folder, false).map_err(|_| "invalid glob directory")?;
            let mut hits = Vec::new();
            for (index, entry) in fs::read_dir(folder)
                .map_err(|_| "invalid glob directory")?
                .enumerate()
            {
                if index >= 10_000 {
                    return Err("glob directory too large".into());
                }
                let e = entry.map_err(|_| "cannot read glob directory")?;
                let name = e.file_name();
                let Some(text) = name.to_str() else {
                    continue;
                };
                if !text.starts_with('.')
                    && supported(Path::new(text))
                    && ignore::basename(pattern, text)
                    && !snap.ignored.blocked(root, &parent.join(text), false)?
                    && e.file_type().is_ok_and(|t| t.is_file())
                {
                    hits.push(parent.join(text));
                }
            }
            hits.sort();
            if hits.len() != 1 {
                return Ok(
                    object! {"operation"=>op,"status"=>if hits.is_empty(){"no_match"}else{"ambiguous"},
                    "data"=>object!{"matches"=>hits.iter().take(32).map(|p|p.to_string_lossy().into_owned()).collect::<Json>(),"total_match_count"=>hits.len()}},
                );
            }
            relative = hits.remove(0);
        }
        if verb == "show" && !supported(&relative) {
            return Err("show_symbol requires a source file".into());
        }
        if snap.ignored.blocked(
            root,
            &relative,
            ResourceDir::open(&root.join(&relative), false).is_ok(),
        )? {
            return Err("AST source excluded by workspace ignore rules".into());
        }
        snap.freeze(&relative)?;
        args.push(if relative.as_os_str().is_empty() {
            ".".to_owned()
        } else {
            relative.to_string_lossy().into_owned()
        });
    }
    if verb == "show" {
        args.extend(values(input, "symbols")?);
    }
    let output = match snap.execute(options, &args) {
        Ok(text) => text,
        Err(e)
            if e.starts_with("# note: no matches") || e.starts_with("# note: symbol not found") =>
        {
            String::new()
        }
        Err(e) => return Err(e),
    };
    let mut status = if output.trim().is_empty() {
        "no_match"
    } else {
        "applied"
    };
    let data = if json && !output.is_empty() {
        let v = Json::parse(&output).map_err(|_| "invalid AST output")?;
        if v.get("tool").and_then(Json::as_str) != Some("ast-outline")
            || v.get("schema_version").and_then(Json::as_u64) != Some(1)
            || v.get("command").and_then(Json::as_str) != Some(verb)
        {
            return Err("invalid AST response envelope".into());
        }
        if v.get("error").is_some() {
            status = "error";
        } else if verb == "grep"
            && v.get("summary")
                .and_then(|s| s.get("total_matches"))
                .and_then(Json::as_u64)
                == Some(0)
        {
            status = "no_match";
        } else if verb == "show" {
            let rows = v
                .get("results")
                .and_then(Json::as_array)
                .unwrap_or_default();
            let count = |r: &Json| {
                r.get("matches")
                    .and_then(Json::as_array)
                    .map_or(0, <[Json]>::len)
            };
            if rows.iter().all(|r| count(r) == 0) {
                status = "no_match";
            } else if rows.iter().any(|r| count(r) > 1) {
                status = "ambiguous";
            }
        }
        v
    } else {
        if output.contains("# WARNING:") {
            status = "partial";
        }
        Json::from(object! {"text"=>&output})
    };
    Ok(
        object! {"operation"=>op,"status"=>status,"version"=>version,"format"=>if json{"json"}else{"text"},
        "data"=>data,"output_bytes"=>output.len(),"warnings"=>Json::Array(vec![])},
    )
}
