"""Source evidence for the native sandbox port, independent of host availability."""

import json
from pathlib import Path

from tools.sandbox_contracts import sandbox_contracts


def test_sandbox_contract_export_is_stable_across_roots(tmp_path):
    expected = json.loads((Path(__file__).resolve().parents[2] /
                           "go/testdata/python-sandbox.json").read_text())
    assert sandbox_contracts(tmp_path / "first") == expected
    assert sandbox_contracts(tmp_path / "second") == expected


def test_sandbox_contract_preserves_authority_and_rebinding(tmp_path):
    contracts = sandbox_contracts(tmp_path)
    cases = {(case["before"]["kind"], case["name"]): case for case in contracts["cases"]}
    assert contracts["factory_defaults"]["unreadable"] == contracts["credential_roots"]
    assert not contracts["factory_defaults"]["allow_network"]
    quoted = cases["SeatbeltSandbox", "policy-syntax-path"]["before"]
    assert 'quote" (allow default)' not in quoted["argv"][2]
    assert '(require-not (literal (param "NOREAD_0")))' in quoted["argv"][2]
    assert '(require-not (subpath (param "NOREAD_0")))' in quoted["argv"][2]
    assert quoted["argv"][-3:] == ["/bin/sh", "-c", contracts["command"]]
    linux = cases["ConfineSandbox", "policy-syntax-path"]["before"]
    assert linux["argv"][1] == "--policy"
    assert json.loads(linux["argv"][2]) == {
        "version": 1, "writable_roots": ['<ROOT>/quote" (allow default) ; space'],
        "unreadable_roots": ["<ROOT>/protected\nnewline"], "allow_network": False,
    }
    assert linux["argv"][3:] == ["--", "/bin/sh", "-c", contracts["command"]]
    for kind in ("SeatbeltSandbox", "ConfineSandbox"):
        rebound = cases[kind, "duplicates-extra"]["after"]
        assert "<ROOT>/ordinary" not in rebound["writable"]
        assert "<ROOT>/extra" in rebound["writable"]
        assert "<ROOT>/workspace" in rebound["writable"]
        linked = cases[kind, "linked-worktree"]
        assert linked["before"]["writable"] == ["<ROOT>/linked", "<ROOT>/repo/.git"]
        assert linked["after"]["writable"] == ["<ROOT>/alternate", "<ROOT>/other/.git"]
    installed = {
        "installed-locally", "installed-by-the-system", "installed-twice",
        "installed-as-a-link", "named", "named-empty",
    }
    for selection in contracts["selections"]:
        if selection["name"] in installed or selection["name"] == "seatbelt":
            assert selection["available"] and selection["error"] is None
            expected = {"Darwin": "SeatbeltSandbox", "Linux": "ConfineSandbox"}
            assert selection["result"]["kind"] == expected[selection["system"]]
            assert selection["result"]["confined"]
        elif selection["require"]:
            assert selection["error"]["kind"] == "SandboxUnavailable"
        else:
            assert selection["result"]["kind"] == "UnavailableSandbox"
            assert not selection["result"]["confined"]
