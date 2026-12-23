#!/usr/bin/env python3
# Related to #432 and #553. Review unpublished work with PR context, without posting local coordinates.
from e2e import Scenario, repos, scenario, wait_file


@scenario
def main(s: Scenario) -> None:
    repo = repos.pr_repo(s.dir / "repo")
    base = repos.git(repo, "rev-parse", "HEAD")
    readme = repo / "README.md"
    repos.write(readme, "# demo\npublished line\n")
    repos.git(repo, "commit", "-qam", "published")
    head = repos.git(repo, "rev-parse", "HEAD")
    repos.write(readme, "# demo\nlocal commit\npublished line\n")
    repos.git(repo, "commit", "-qam", "unpublished")
    repos.write(readme, "# demo\nlocal commit\npublished line\nunsaved draft\n")
    repos.write(repo / "A.txt", "staged change\n")
    repos.git(repo, "add", "A.txt")
    editor = s.dir / "editor"
    repos.write(editor, '#!/bin/sh\nfor arg do if test -f "$arg"; then realpath "$arg" > "$0.path"; fi; done\n')
    editor.chmod(0o755)
    env = {"EDITOR": str(editor), "E2E_BASE_OID": base, "E2E_HEAD_OID": head, "E2E_VARIANT": "threads_and_commits"}
    tui = s.start("pr", "1", "--local", cwd=repo, env=env)
    tui.wait_for("unsaved draft").expect("local commit").expect("PR Description")
    tui.wait_for("remote open thread: please reword").expect("staged change")
    screen = tui.diff_pane(tui.screen())
    assert screen.index("published line") < screen.index("please reword") < screen.index("unsaved draft"), screen
    tui.cursor_on("staged change").keys("e")
    assert wait_file(s.dir / "editor.path").read_text().strip() == str((repo / "A.txt").resolve())
    tui.wait_for("Reloaded local PR").cursor_on("staged change").keys("r").wait_for("Files · 1/2")
    tui.cmd("submit approve").wait_for("remote PR")
    assert not tui.posts()
    repos.write(readme, "# demo\nlocal commit\nreplacement line\n")
    tui.cmd("e").wait_for("replacement line").wait_gone("remote open thread").expect("Files · 1/2")
    tui.cmd("comments all").wait_for("remote open thread").expect("outdated")
    repos.write(readme, "# demo\npublished line\nrestored thread\n")
    tui.cmd("comments unresolved")
    tui.cmd("e").wait_for("restored thread").wait_for("remote open thread").expect("Files · 1/2")
    tui.quit()

    repos.git(repo, "checkout", "-q", "-f", base)
    result = s.cli_result("--no-update-check", "pr", "1", "--local", cwd=repo, env=env)
    assert result.rc == 1 and "Check out PR #1" in result.out, result.out
