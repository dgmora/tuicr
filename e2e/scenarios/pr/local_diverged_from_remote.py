#!/usr/bin/env python3
# Related to #432 and #553: `pr --local` reviews a diverged checkout as it is and says what the remote has extra.
from e2e import Scenario, repos, scenario


@scenario
def main(s: Scenario) -> None:
    remote = repos.pr_repo(s.dir / "remote")
    base = repos.git(remote, "rev-parse", "HEAD")
    repo = repos.pr_repo(s.dir / "repo")
    repos.write(remote / "README.md", "# demo\npublished line\n")
    repos.git(remote, "commit", "-qam", "published commit")
    repos.write(remote / "README.md", "# demo\npublished line\nanother one\n")
    repos.git(remote, "commit", "-qam", "another published commit")
    head = repos.git(remote, "rev-parse", "HEAD")
    repos.git(remote, "update-ref", "refs/pull/1/head", head)

    repos.git(repo, "checkout", "-qb", "feature/greet")
    repos.write(repo / "README.md", "# demo\nrewritten locally\n")
    repos.git(repo, "commit", "-qam", "rewritten commit")
    local = repos.git(repo, "rev-parse", "HEAD")
    # Only git itself follows this: tuicr must still see the GitHub URL.
    redirect = {
        "GIT_CONFIG_COUNT": "1",
        "GIT_CONFIG_KEY_0": f"url.{remote}.insteadOf",
        "GIT_CONFIG_VALUE_0": "https://github.com/octo/demo.git",
    }
    env = redirect | {"E2E_BASE_OID": base, "E2E_HEAD_OID": head}
    diverged = r"Remote has 2 commits not in your checkout \(diverged\)"
    tui = s.start("pr", "1", "--local", cwd=repo, env=env)
    tui.wait_for("rewritten locally").expect(diverged).expect("PR Description").reject("published line")
    tui.cursor_on("rewritten locally").comment("line note")
    tui.cmd("e").wait_for(diverged).expect("rewritten locally").expect("line note")
    assert repos.git(repo, "rev-parse", "feature/greet") == local
    assert repos.git(repo, "status", "--porcelain") == ""
    tui.quit()

    repos.git(repo, "checkout", "-q", base)
    result = s.cli_result("--no-update-check", "pr", "1", "--local", cwd=repo, env=env)
    assert result.rc == 1 and "Check out PR #1" in result.out, result.out
