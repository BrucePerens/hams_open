# SPDX-License-Identifier: AGPL-3.0-or-later
"""check_program_growth.py on small throwaway git repositories."""

import json
import os
import subprocess

import pytest

import check_program_growth as growth


def git(repo, *args):
    subprocess.run(["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args], check=True, capture_output=True)


def write(repo, path, lines):
    target = repo / path
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("x\n" * lines)


def repo_with(tmp_path, files, reviewed=20):
    git(tmp_path, "init", "-q", "-b", "main")
    for path, lines in files.items():
        write(tmp_path, path, lines)
    config = {"file_lines": 10, "review_growth_percent": 50, "programs": {"prog": {"lines": reviewed, "date": "2026-01-01", "commit": "0"}}}
    (tmp_path / "docs").mkdir()
    (tmp_path / "docs" / "programs.json").write_text(json.dumps(config))
    git(tmp_path, "add", "-A")
    git(tmp_path, "commit", "-qm", "base")
    return tmp_path


def run(repo, capsys, *extra):
    code = growth.main([str(repo), "--base", "main", *extra])
    return code, capsys.readouterr().out


# Tests [@ANCHOR: check_program_growth:grown_files]
def test_only_a_large_file_that_grew_warns(tmp_path, capsys):
    repo = repo_with(tmp_path, {"prog/big.py": 15, "prog/small.py": 2}, reviewed=1000)
    assert run(repo, capsys)[0] == 0
    write(repo, "prog/big.py", 14)
    write(repo, "prog/small.py", 9)
    assert run(repo, capsys)[0] == 0
    write(repo, "prog/big.py", 16)
    write(repo, "prog/new.rs", 11)
    code, out = run(repo, capsys)
    assert code == 1
    assert "prog/big.py: 16 lines (was 15)" in out
    assert "prog/new.rs: 11 lines (was 0)" in out


# Tests [@ANCHOR: check_program_growth:warnings]
# Tests [@ANCHOR: check_program_growth:program_lines]
# Tests [@ANCHOR: check_program_growth:record]
def test_growth_since_the_review_warns_until_a_new_review_is_recorded(tmp_path, capsys):
    repo = repo_with(tmp_path, {"prog/a.py": 9, "prog/b.py": 9})
    assert run(repo, capsys)[0] == 0
    for name in ("c", "d"):
        write(repo, f"prog/{name}.py", 9)
    code, out = run(repo, capsys)
    assert code == 1
    assert "prog: 36 lines, 80% more than the 20 recorded 2026-01-01" in out
    assert growth.main([str(repo), "--record", "prog/"]) == 0
    assert run(repo, capsys)[0] == 0


# Tests [@ANCHOR: check_program_growth:counted]
def test_vendored_and_non_source_files_are_not_counted():
    assert growth.counted("daemons/x/src/lib.rs")
    assert growth.counted("daemons/x/src/lib/a.rs")
    assert not growth.counted("mod/static/lib/jquery.js")
    assert not growth.counted("daemons/x/vendor/y.rs")
    assert not growth.counted("docs/a.md")


@pytest.mark.parametrize("target", ["absent", "a_file"])
def test_a_missing_or_non_directory_target_is_not_a_pass(tmp_path, capsys, target):
    (tmp_path / "a_file").write_text("x\n")
    with pytest.raises(SystemExit) as stopped:
        growth.main([str(tmp_path / target)])
    assert stopped.value.code == 2
    assert "check_program_growth.py" in capsys.readouterr().err


def test_no_config_and_a_missing_base(tmp_path, capsys):
    assert growth.main([str(tmp_path)]) == 0
    repo = repo_with(tmp_path, {"prog/a.py": 1})
    assert growth.main([str(repo), "--base", "no-such-ref"]) == 1
    assert "cannot check" in capsys.readouterr().out
    assert os.path.isfile(repo / "docs" / "programs.json")
