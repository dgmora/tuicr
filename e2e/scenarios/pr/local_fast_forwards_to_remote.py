#!/usr/bin/env python3
# Related to #432 and #553: `pr --local` fast-forwards the PR branch to commits pushed elsewhere, on open and on `:e`.
import json
from pathlib import Path

from e2e import Scenario, repos, scenario


@scenario
def main(s: Scenario) -> None:
    remote = repos.pr_repo(s.dir / "remote")
    base = repos.git(remote, "rev-parse", "HEAD")
    repo = repos.pr_repo(s.dir / "repo")
    repos.git(repo, "checkout", "-qb", "feature/greet")
    repos.write(repo / "README.md", "# demo\nfirst line\n")
    repos.git(repo, "commit", "-qam", "first commit")
    repos.git(remote, "fetch", "-q", str(repo), "feature/greet")
    repos.git(remote, "checkout", "-q", "FETCH_HEAD")
    # Only git itself follows this: tuicr must still see the GitHub URL.
    redirect = {
        "GIT_CONFIG_COUNT": "1",
        "GIT_CONFIG_KEY_0": f"url.{remote}.insteadOf",
        "GIT_CONFIG_VALUE_0": "https://github.com/octo/demo.git",
    }
    variant = s.dir / "variant"
    variant.mkdir()
    fixture = Path(__file__).resolve().parents[2] / "data/github/pr_view.json"
    info = json.loads(fixture.read_text()) | {"baseRefOid": base}

    def push(content: str, message: str) -> str:
        repos.write(remote / "README.md", content)
        repos.git(remote, "commit", "-qam", message)
        head = repos.git(remote, "rev-parse", "HEAD")
        repos.git(remote, "update-ref", "refs/pull/1/head", head)
        (variant / "pr_view.json").write_text(json.dumps(info | {"headRefOid": head}))
        return head

    second = push("# demo\nfirst line\nsecond line\n", "second commit")
    repos.write(repo / "A.txt", "unsaved draft\n")
    tui = s.start("pr", "1", "--local", cwd=repo, env=redirect | {"E2E_VARIANT": str(variant)})
    tui.wait_for("second line").expect("unsaved draft").expect("Fast-forwarded to 1 new remote commit")
    assert repos.git(repo, "rev-parse", "feature/greet") == second
    tui.cursor_on("first line").comment("line note")

    third = push("# demo\nfirst line\nsecond line\nthird line\n", "third commit")
    tui.cmd("e").wait_for("third line").wait_for("Fast-forwarded to 1 new remote commit")
    tui.expect("unsaved draft").check("line note", "the comment is gone after the fast-forward")
    assert repos.git(repo, "rev-parse", "HEAD") == third

    repos.write(repo / "README.md", "# demo\nfirst line\nsecond line\nthird line\nmy own edit\n")
    push("# demo\nfirst line\nsecond line\nthird line\nfourth line\n", "fourth commit")
    tui.cmd("e").wait_for("my own edit").wait_for("Remote has 1 commit not in your checkout")
    tui.reject("fourth line").check("line note", "the comment is gone after a refused fast-forward")
    assert repos.git(repo, "rev-parse", "HEAD") == third
    assert "my own edit" in (repo / "README.md").read_text()
    tui.quit()
