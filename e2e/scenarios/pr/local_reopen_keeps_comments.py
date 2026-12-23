#!/usr/bin/env python3
# Related to #432 and #553: `pr --local` resumes the last local review of the branch after new commits.
from e2e import Scenario, repos, scenario


@scenario
def main(s: Scenario) -> None:
    repo = repos.pr_repo(s.dir / "repo")
    base = repos.git(repo, "rev-parse", "HEAD")
    repos.git(repo, "checkout", "-qb", "topic")
    repos.write(repo / "A.txt", "keep reviewed\n")
    repos.git(repo, "add", "A.txt")
    repos.git(repo, "commit", "-qm", "add reviewed file")
    repos.write(repo / "README.md", "# demo\npublished line\n")
    repos.git(repo, "commit", "-qam", "published commit")
    env = {"E2E_BASE_OID": base, "E2E_HEAD_OID": repos.git(repo, "rev-parse", "HEAD")}
    tui = s.start("pr", "1", "--local", cwd=repo, env=env)
    tui.wait_for("keep reviewed").wait_for("published line")
    tui.cursor_on("keep reviewed").keys("r").wait_for("Files · 1/2")
    tui.cursor_on("published line").comment("line note").keys("r").wait_for("Files · 2/2")
    tui.quit()

    repos.write(repo / "README.md", "# demo\npublished line\nunpublished change\n")
    repos.git(repo, "commit", "-qam", "unpublished commit")
    tui = s.start("pr", "1", "--local", cwd=repo, env=env, keep=True)
    tui.wait_for("unpublished change")
    tui.check("line note", "the comment from the branch's last local review is gone after reopening")
    tui.expect("Files · 1/2")
    tui.quit()

    repos.git(repo, "checkout", "-qb", "other")
    repos.write(repo / "README.md", "# demo\npublished line\nother change\n")
    repos.git(repo, "commit", "-qam", "other commit")
    tui = s.start("pr", "1", "--local", cwd=repo, env=env, keep=True)
    tui.wait_for("other change").reject("line note")
    tui.quit()
