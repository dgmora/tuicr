#!/usr/bin/env python3
# Related to #432 and #553: `:e` in a `pr --local` review keeps every comment when a new commit changes the files.
from e2e import Scenario, repos, scenario


@scenario
def main(s: Scenario) -> None:
    repo = repos.pr_repo(s.dir / "repo")
    base = repos.git(repo, "rev-parse", "HEAD")
    repos.write(repo / "A.txt", "keep reviewed\n")
    repos.git(repo, "add", "A.txt")
    repos.git(repo, "commit", "-qm", "add reviewed file")
    repos.write(repo / "README.md", "# demo\npublished line\n")
    repos.git(repo, "commit", "-qam", "published commit")
    head = repos.git(repo, "rev-parse", "HEAD")
    tui = s.start("pr", "1", "--local", cwd=repo, env={"E2E_BASE_OID": base, "E2E_HEAD_OID": head})
    tui.wait_for("keep reviewed").wait_for("published line")
    tui.cursor_on("keep reviewed").keys("r").wait_for("Files · 1/2")
    tui.cursor_on("published line").comment("line note").comment("file note", key="C")
    tui.comment("review note", key=";c").keys("r").wait_for("Files · 2/2")

    repos.write(repo / "README.md", "# demo\npublished line\nunpublished change\n")
    repos.git(repo, "commit", "-qam", "unpublished commit")
    tui.cmd("e").wait_for("unpublished change").wait_for("Files · 1/2")
    tui.check("line note", "the line comment on the changed file is gone after :e")
    tui.check("file note", "the file comment on the changed file is gone after :e")
    tui.check("review note", "the review comment is gone after :e")

    assert sorted(s.session_comments()) == ["file note", "line note", "review note"], s.session_comments()
    assert s.session_reviewed("A.txt") and not s.session_reviewed("README.md")
    tui.quit()
