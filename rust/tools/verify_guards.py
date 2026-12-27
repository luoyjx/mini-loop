"""Check that Rust regressions fail a specific passing test in an isolated copy."""

from pathlib import Path
import os
import shutil
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]
CASES = (
    ("ml-policy", "gate.rs", "a_read_only_session_does_not_even_ask",
     "&& tool.risk != Some(Risk::Read)", "&& tool.risk == Some(Risk::Read)"),
    ("ml-store", "journal.rs", "of_all_who_begin_the_same_call_one_may_run_it",
     "return known.of(call).map(Some);", "return known.of(call).map(|_| None);"),
    ("ml-provider", "budget.rs", "work_starts_until_everything_is_spent",
     "limit > 0 && used >= limit", "limit > 0 && used > limit"),
    ("ml-context", "meter.rs", "growth_counts_from_the_smallest_size_since_the_summary",
     "used - *left", "used"),
    ("ml-exec", "sandbox.rs", "only_reciprocal_git_markers_grant_the_shared_directory",
     "registered.as_os_str() == marker.as_os_str()", "registered.is_absolute()"),
)


def exercise(workspace, package, case, expected):
    result = subprocess.run(
        ["cargo", "test", "--offline", "--locked", "-p", package, "--lib", case,
         "--", "--test-threads=2"],
        cwd=workspace, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        timeout=300, env={**os.environ, "CARGO_BUILD_JOBS": "2"},
    )
    # A failed build, an empty selection or an unrelated failure proves nothing.
    success = expected == "ok"
    if (result.returncode != (0 if success else 101)
            or "running 1 test\n" not in result.stdout
            or f"::{case} ... {expected}" not in result.stdout
            or f"test result: {expected}." not in result.stdout):
        raise RuntimeError(f"{package}/{case} expected {expected}\n{result.stdout[-3000:]}")


def main():
    with tempfile.TemporaryDirectory() as temp:
        workspace = Path(temp) / "rust"
        shutil.copytree(ROOT, workspace, ignore=shutil.ignore_patterns("target", "__pycache__"))
        fixtures = Path(temp) / "go" / "testdata"
        fixtures.mkdir(parents=True)
        shutil.copyfile(ROOT.parent / "go/testdata/python-sandbox.json", fixtures / "python-sandbox.json")
        for package, file, case, before, after in CASES:
            source = workspace / "crates" / package / "src" / file
            original = source.read_text()
            if original.count(before) != 1:
                raise ValueError(f"stale or ambiguous anchor in {package}/{file}")
            exercise(workspace, package, case, "ok")
            source.write_text(original.replace(before, after))
            try:
                exercise(workspace, package, case, "FAILED")
            finally:
                source.write_text(original)
            print(f"caught {package}/{case}", flush=True)


if __name__ == "__main__":
    main()
