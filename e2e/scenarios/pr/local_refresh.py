#!/usr/bin/env python3
# Related to #432 and #553: refresh local and published commits in an open PR session.
import json
from pathlib import Path

from e2e import Scenario, repos, scenario


@scenario
def main(s: Scenario) -> None:
    repo = repos.pr_repo(s.dir / "repo")
    base = repos.git(repo, "rev-parse", "HEAD")
    repos.write(repo / "A.txt", "keep reviewed\n")
    repos.git(repo, "add", "A.txt")
    repos.git(repo, "commit", "-qm", "add reviewed file")
    repos.write(repo / "README.md", "# demo\npublished line\n")
    repos.git(repo, "add", "-A")
    repos.git(repo, "commit", "-qm", "published commit")
    head = repos.git(repo, "rev-parse", "HEAD")
    fixtures = Path(__file__).resolve().parents[2] / "data/github/threads_and_commits"
    variant = s.dir / "variant"
    variant.mkdir()
    info = json.loads((fixtures / "pr_view.json").read_text())
    info.update(baseRefOid=base, headRefOid=head)
    (variant / "pr_view.json").write_text(json.dumps(info))
    (variant / "threads.json").write_text((fixtures / "threads.json").read_text())
    tui = s.start("pr", "1", "--local", cwd=repo, env={"E2E_VARIANT": str(variant)})
    tui.wait_for("keep reviewed").wait_for("please reword")
    tui.cursor_on("keep reviewed").keys("r").wait_for("Files · 1/2")
    tui.cursor_on("published line").keys("r").wait_for("Files · 2/2")
    repos.write(repo / "README.md", "# demo\npublished line\nunpublished change\n")
    repos.git(repo, "commit", "-qam", "unpublished commit")
    tui.cmd("e").wait_for("unpublished change").wait_for("unpublished commit").expect("Files · 1/2")
    # Simulate the push and new PR metadata/comments, without restarting tuicr.
    info.update(headRefOid=repos.git(repo, "rev-parse", "HEAD"), title="Updated PR title")
    (variant / "pr_view.json").write_text(json.dumps(info))
    (variant / "threads.json").write_text(
        (fixtures / "threads.json").read_text().replace("please reword", "new remote feedback")
    )
    tui.cmd("e").wait_for("Updated PR title").wait_for("new remote feedback").expect("Files · 1/2")
    # Same published revision: a later local commit must also refresh, as must new comments.
    info.update(title="Same-head title")
    (variant / "pr_view.json").write_text(json.dumps(info))
    (variant / "threads.json").write_text(
        (fixtures / "threads.json").read_text().replace("please reword", "same head feedback")
    )
    repos.write(repo / "README.md", "# demo\npublished line\nunpublished change\nfurther local change\n")
    repos.git(repo, "commit", "-qam", "further commit")
    tui.cmd("e").wait_for("further local change").wait_for("Same-head title")
    tui.wait_for("further commit").wait_for("same head feedback").expect("Files · 1/2")
    # No commit or checkout changes: refresh the remote context anyway.
    info.update(title="Metadata only")
    (variant / "pr_view.json").write_text(json.dumps(info))
    (variant / "threads.json").write_text(
        (fixtures / "threads.json").read_text().replace("please reword", "latest feedback")
    )
    tui.cmd("e").wait_for("Metadata only").wait_for("latest feedback").expect("Files · 1/2")
    tui.cmd("submit approve").wait_for("remote PR")
    assert not tui.posts()
    tui.quit()
