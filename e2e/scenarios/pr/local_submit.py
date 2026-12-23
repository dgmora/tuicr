#!/usr/bin/env python3
# Related to #432 and #553: `:submit` from `pr --local` posts comments at their published lines and keeps the comments
# on unpublished lines as drafts.
from e2e import Scenario, repos, scenario


@scenario
def main(s: Scenario) -> None:
    repo = repos.pr_repo(s.dir / "repo")
    base = repos.git(repo, "rev-parse", "HEAD")
    readme = repo / "README.md"
    repos.write(readme, "# demo\npublished line\nlast published\n")
    repos.git(repo, "commit", "-qam", "published")
    head = repos.git(repo, "rev-parse", "HEAD")
    repos.write(readme, "# demo\nlocal commit\npublished line\nlast published\n")
    repos.git(repo, "commit", "-qam", "unpublished")
    repos.write(readme, "# demo\nlocal commit\npublished line\nlast published\nunsaved line\n")
    tui = s.start("pr", "1", "--local", cwd=repo, env={"E2E_BASE_OID": base, "E2E_HEAD_OID": head})
    tui.wait_for("unsaved line")
    tui.cursor_on("old line").comment("old side note")
    tui.cursor_on("local commit").comment("unpublished note")
    tui.cursor_on("published line").comment("published note")
    tui.cursor_on("unsaved line").comment("worktree note")

    tui.cmd("submit comment").wait_for("2 comments cannot be posted inline")
    tui.expect("Not published yet.*unpublished note").expect("Not published yet.*worktree note")
    tui.keys("s").wait_for("Submit review to GitHub").expect("Inline: 2").keys("y")
    tui.wait_for("Submitted GitHub review #1001").wait_gone("old side note").wait_gone(" published note")
    posts = tui.posts()
    assert len(posts) == 1, posts
    payload = posts[0]["payload"]
    assert payload["commit_id"] == head, payload
    assert sorted((c["path"], c["line"], c["side"], c["body"]) for c in payload["comments"]) == [
        ("README.md", 2, "LEFT", "old side note"),
        ("README.md", 2, "RIGHT", "published note"),
    ], payload
    tui.expect("unpublished note").expect("worktree note")
    assert sorted(s.session_comments()) == ["unpublished note", "worktree note"], s.session_comments()
    tui.quit()
