#!/usr/bin/env python3
# With `comment_vim = true`, Esc after a lone `c` drops it, so a following `ciw` changes one word, not the line.
from e2e import Scenario, repos, scenario


@scenario
def main(s: Scenario) -> None:
    repo = repos.git_repo(s.dir / "repo")
    repos.write(s.dir / "config" / "tuicr" / "config.toml", "comment_vim = true\n")
    tui = s.start("-r", "HEAD~2..HEAD", cwd=repo, keep=True)
    tui.wait_for("Files · 0/8").keys("Escape")
    tui.cursor_on("4 ▌ second line")
    tui.keys("c").wait_for("INSERT")
    tui.keys("keep this text").wait_for("keep this text")
    tui.keys("Escape").wait_for("NORMAL")
    tui.keys("0").keys("c").keys("Escape").wait_for("again to cancel")
    tui.keys("ciw").wait_for("INSERT")
    tui.keys("word")
    tui.keys("Escape").wait_for("NORMAL")
    tui.keys("Enter").keys("Enter")  # Normal mode: Enter arms, a second Enter saves
    tui.keys("m").wait_for("word")
    tui.save()
    assert s.session_comments() == ["word this text"], f"want Esc to drop the first `c`: {s.session_comments()}"
    tui.quit()
