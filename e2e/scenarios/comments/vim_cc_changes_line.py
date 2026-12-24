#!/usr/bin/env python3
# With `comment_vim = true`, `cc` in Normal mode clears the current comment line and enters Insert mode.
from e2e import Scenario, repos, scenario


@scenario
def main(s: Scenario) -> None:
    repo = repos.git_repo(s.dir / "repo")
    repos.write(s.dir / "config" / "tuicr" / "config.toml", "comment_vim = true\n")
    tui = s.start("-r", "HEAD~2..HEAD", cwd=repo, keep=True)
    tui.wait_for("Files · 0/8").keys("Escape")
    tui.cursor_on("4 ▌ second line")
    tui.keys("c").wait_for("INSERT")
    tui.keys("first").keys("Enter").keys("dropme").keys("Enter").keys("last")
    tui.wait_for("last")
    tui.keys("Escape").wait_for("NORMAL")
    tui.keys("k").keys("cc")
    tui.keys("new")
    tui.keys("Escape").wait_for("NORMAL")
    tui.keys("Enter").keys("Enter")  # Normal mode: Enter arms, a second Enter saves
    tui.keys("m").wait_for("first")
    tui.save()
    assert s.session_comments() == ["first\nnew\nlast"], (
        f"want `cc` to replace only the middle line: {s.session_comments()}"
    )
    tui.quit()
