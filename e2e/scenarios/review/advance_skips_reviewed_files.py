#!/usr/bin/env python3
# Covers #1112: with `advance_on_reviewed = true`, `R` skips a file already marked reviewed even while its diff is
# open, and lands on the next file that still needs review.
from e2e import Scenario, because, repos, scenario


@scenario
def main(s: Scenario) -> None:
    r = repos.empty_repo(s.dir / "repo")
    names = ("a", "b", "c")
    for name in names:
        repos.write(r / f"{name}.txt", f"old {name}\n")
    repos.git(r, "add", "-A")
    repos.git(r, "commit", "-qm", "base")
    for name in names:
        repos.write(r / f"{name}.txt", f"new {name}\n")
    repos.write(s.dir / "config" / "tuicr" / "config.toml", "advance_on_reviewed = true\n")
    tui = s.start("-w", cwd=r, keep=True).wait_for("new c").keys("Escape")

    tui.cursor_on("new b")
    tui.keys("r").wait_for("Files · 1/3").wait_gone("new b")
    tui.keys("{").wait_for(r"┌ b\.txt ─")
    tui.keys("Space").wait_for("new b")

    tui.keys("g").cursor_on("new a")
    tui.keys("R").wait_for("Hunk marked reviewed").settle()
    tui.keys("j")
    with because("`R` moved into the reviewed b.txt instead of on to c.txt"):
        tui.wait_for("▶.*old c")
    tui.quit()
