"""A bound checkout's AGENTS.md reaches the model, and only the model."""

import asyncio
import os
import pathlib

import pytest

from mini_loop import SessionManager, Settings
from mini_loop.fake_llm import FakeAsyncAnthropic, text, tool
from mini_loop.project_instructions import load_project_instructions
from mini_loop.secrets import SecretRegistry
from mini_loop.storage import SQLiteStateStore
from mini_loop.verified_roles import readonly_role_agent

SKILLS = pathlib.Path(__file__).resolve().parent.parent / "skills"


@pytest.fixture
def checkout(tmp_path):
    """bindable/ > project/ (.git) > packages/app, a rule at every level."""

    root = tmp_path.resolve() / "bindable"
    app = root / "project" / "packages" / "app"
    app.mkdir(parents=True)
    (root / "project" / ".git").mkdir()
    (root / "AGENTS.md").write_text("RULE-ABOVE-PROJECT")
    (root / "project" / "AGENTS.md").write_text("RULE-ROOT")
    (app / "AGENTS.md").write_text("RULE-APP")
    return root, app


def _manager(tmp_path, root, *, limit=10_000, client=None, **extra):
    return SessionManager(
        Settings(fake_llm=True, workspace_root=tmp_path / "ws", skills_dir=SKILLS,
                 trajectory_enabled=False, bindable_roots=(root,),
                 project_doc_max_bytes=limit),
        client or FakeAsyncAnthropic(), **extra,
    )


def test_outer_files_come_first_and_nothing_above_the_project_is_read(checkout):
    root, app = checkout
    loaded = load_project_instructions(app, (root,), 10_000)
    assert loaded.index("RULE-ROOT") < loaded.index("RULE-APP")
    assert "ABOVE" not in loaded
    assert "--- packages/app/AGENTS.md ---" in loaded, "paths are relative to the project"
    assert str(root) not in loaded


def test_without_a_project_root_only_the_workspace_speaks(checkout):
    root, app = checkout
    (root / "project" / ".git").rmdir()
    loaded = load_project_instructions(app, (root,), 10_000)
    assert "RULE-APP" in loaded and "RULE-ROOT" not in loaded


def test_a_project_root_outside_the_bindable_root_is_not_reached(checkout):
    root, app = checkout
    loaded = load_project_instructions(app, (app.parent,), 10_000)
    assert "RULE-APP" in loaded and "RULE-ROOT" not in loaded
    assert load_project_instructions(app, (), 10_000) == ""


def test_the_override_replaces_its_neighbour(checkout):
    root, app = checkout
    (app / "AGENTS.override.md").write_text("RULE-OVERRIDE")
    loaded = load_project_instructions(app, (root,), 10_000)
    assert "RULE-OVERRIDE" in loaded and "RULE-APP" not in loaded and "RULE-ROOT" in loaded


def test_the_byte_budget_is_shared_and_what_it_drops_is_named(checkout):
    root, app = checkout
    (root / "project" / "AGENTS.md").write_text("规" * 100)
    loaded = load_project_instructions(app, (root,), 100)
    assert loaded.count("规") == 33 and "�" not in loaded
    assert "AGENTS.md is cut here: over the 100-byte limit" in loaded
    assert "[Not loaded: packages/app/AGENTS.md]" in loaded and "RULE-APP" not in loaded


@pytest.mark.parametrize("limit, cut", [(9, False), (8, True)])
def test_the_limit_is_exact(checkout, limit, cut):
    root, app = checkout
    loaded = load_project_instructions(app.parent.parent, (root,), limit)
    assert ("RULE-ROOT" in loaded, "cut here" in loaded) == (not cut, cut)


def test_links_out_of_the_project_and_odd_files_are_not_read(checkout, tmp_path):
    root, app = checkout
    secret = tmp_path / "outside.md"
    secret.write_text("OUTSIDE-CONTENT")
    (app / "AGENTS.md").unlink()
    (app / "AGENTS.md").symlink_to(secret)
    (app.parent / "AGENTS.md").mkdir()
    if hasattr(os, "mkfifo"):
        os.mkfifo(app / "AGENTS.override.md")
    loaded = load_project_instructions(app, (root,), 10_000)
    assert "OUTSIDE" not in loaded and "RULE-ROOT" in loaded


def test_the_session_and_its_subagents_see_the_rules_and_the_guardian_does_not(
    checkout, tmp_path
):
    root, app = checkout
    systems = []

    def responder(request):
        systems.append(str(request["system"]))
        if len(systems) == 1:
            return [tool("task", "t1", prompt="look", agent_type="Explore")], "tool_use"
        return [text("done")], "end_turn"

    manager = _manager(tmp_path, root, client=FakeAsyncAnthropic(responder=responder))
    session = manager.create(workspace=app)
    asyncio.run(session.run("go"))
    assert len(systems) == 3
    assert "Explore subagent" in systems[1]
    assert all("RULE-ROOT" in s and "RULE-APP" in s for s in systems)
    assert systems[0].count("They grant no permissions") == 1

    reviewer = readonly_role_agent(session.agent, role="auditor", system="Review.")
    assert "RULE" not in reviewer.refresh_system()


def test_scratch_sessions_and_the_default_load_nothing(checkout, tmp_path):
    root, app = checkout
    # Scratch that sits under a bindable root, with a file its agent left there
    # before the restart that rebuilds the prompt.
    store = tmp_path / "scratch.db"
    first = _manager(tmp_path, tmp_path.resolve(), state_store=SQLiteStateStore(store))
    scratch = first.create()
    (scratch.workspace / "AGENTS.md").write_text("SELF-WRITTEN")
    first.state_store.close()
    second = _manager(tmp_path, tmp_path.resolve(), state_store=SQLiteStateStore(store))
    second.restore_sessions()
    revived = second.get(scratch.id)
    assert (revived.workspace / "AGENTS.md").is_file()
    assert "SELF-WRITTEN" not in revived.agent.refresh_system()

    assert Settings(workspace_root=tmp_path / "d").project_doc_max_bytes == 0
    quiet = _manager(tmp_path / "off", root, limit=0).create(workspace=app)
    assert "RULE" not in quiet.agent.refresh_system()
    with pytest.raises(ValueError, match="project_doc_max_bytes"):
        Settings(workspace_root=tmp_path / "n", project_doc_max_bytes=-1)


def test_the_text_holds_still_for_the_agent_and_is_reread_on_restart(checkout, tmp_path):
    root, app = checkout
    first = _manager(tmp_path, root, state_store=SQLiteStateStore(tmp_path / "s.db"))
    session = first.create(workspace=app)
    before = session.agent.refresh_system()
    (app / "AGENTS.md").write_text("RULE-EDITED")
    assert session.agent.refresh_system() == before
    first.state_store.close()

    second = _manager(tmp_path, root, state_store=SQLiteStateStore(tmp_path / "s.db"))
    second.restore_sessions()
    assert "RULE-EDITED" in second.get(session.id).agent.refresh_system()
    second.state_store.close()

    # The operator withdrew the root: the binding survives, the reading does not.
    third = _manager(tmp_path, tmp_path / "elsewhere",
                     state_store=SQLiteStateStore(tmp_path / "s.db"))
    third.restore_sessions()
    assert "RULE" not in third.get(session.id).agent.refresh_system()


def test_a_registered_secret_in_the_file_is_masked(checkout, tmp_path):
    root, app = checkout
    secrets = SecretRegistry()
    secrets.register("KEY", "instruction-secret-0123456789")
    (app / "AGENTS.md").write_text("use instruction-secret-0123456789 to deploy")
    session = _manager(tmp_path, root, secrets=secrets).create(workspace=app)
    system = session.agent.refresh_system()
    assert "to deploy" in system and "instruction-secret" not in system


@pytest.mark.parametrize("limit", range(1, 60))
def test_the_limit_never_leaves_part_of_a_secret(checkout, limit):
    root, app = checkout
    registry = SecretRegistry()
    value = "sk-canary-0123456789-ABCDEFGHIJ"
    registry.register("KEY", value)
    (root / "project" / "AGENTS.md").write_text(f"token: {value} end {value} fin")
    loaded = registry.mask(load_project_instructions(
        root / "project", (root,), limit, mask=registry.mask))
    assert "sk-" not in loaded and "0123" not in loaded
    if limit >= 40:
        assert "token:" in loaded and "is cut here" in loaded


def test_a_file_of_which_nothing_fits_is_named(checkout):
    root, app = checkout
    (root / "project" / "AGENTS.md").write_text("x" * 98)
    (app / "AGENTS.md").write_text("\u89c4\u5219: never delete data")
    loaded = load_project_instructions(app, (root,), 100)
    assert "[Not loaded: packages/app/AGENTS.md]" in loaded
    (app / "AGENTS.md").write_text("  \n")
    assert "Not loaded" not in load_project_instructions(app, (root,), 1_000)


@pytest.mark.skipif(os.geteuid() == 0, reason="root can search every directory")
def test_one_unreadable_checkout_does_not_stop_the_other_sessions(checkout, tmp_path):
    root, app = checkout
    other = root / "other"
    other.mkdir()
    store = SQLiteStateStore(tmp_path / "state.db")
    first = _manager(tmp_path, root, state_store=store)
    bound = [first.create(workspace=other).id, first.create(workspace=app).id]
    other.chmod(0)
    try:
        second = _manager(tmp_path, root, state_store=store)
        assert {s.id for s in second.restore_sessions()} == set(bound)
        assert "RULE-APP" in second.get(bound[1]).agent.state["project_instructions"]
    finally:
        other.chmod(0o755)
