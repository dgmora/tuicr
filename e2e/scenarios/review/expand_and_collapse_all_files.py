#!/usr/bin/env python3
# Covers #1112: `zR` opens every collapsed file (reviewed, generated, or shut with `Space`) without changing its
# reviewed mark, and `zM` folds the reviewed and generated ones again. A file shut with `Space` stays shut.
from e2e import Scenario, because, repos, scenario


@scenario
def main(s: Scenario) -> None:
    r = repos.empty_repo(s.dir / "repo")
    names = ("a.txt", "b.txt", "c.txt", "z.pb.go")
    repos.write(r / ".gitattributes", "*.pb.go linguist-generated=true\n")
    for name in names:
        repos.write(r / name, f"old {name}\n")
    repos.git(r, "add", "-A")
    repos.git(r, "commit", "-qm", "base")
    for name in names:
        repos.write(r / name, f"new {name}\n")
    tui = s.start("-w", cwd=r).wait_for(r"new c\.txt").keys("Escape")
    tui.reject(r"new z\.pb\.go")

    tui.cursor_on(r"new a\.txt")
    tui.keys("r").wait_for("Files · 1/4").wait_gone(r"new a\.txt")
    tui.cursor_on(r"new b\.txt")
    tui.keys("Space").wait_gone(r"new b\.txt")
    tui.cursor_on(r"new c\.txt")

    with because("`zR` did not open the collapsed files"):
        tui.keys("zR").wait_for(r"new z\.pb\.go").expect("Expanded 3 file")
    assert "new c.txt" in tui.cursor_row(), f"the cursor left its line: {tui.cursor_row()}"
    tui.keys("g").wait_for(r"new a\.txt").expect(r"new b\.txt").expect("Files · 1/4")

    tui.cursor_on(r"new b\.txt")
    tui.keys("Space").wait_gone(r"new b\.txt")
    with because("`zM` did not fold the reviewed and generated files"):
        tui.keys("zM").wait_gone(r"new a\.txt").wait_gone(r"new z\.pb\.go")
    tui.expect(r"new c\.txt").expect("Files · 1/4").reject(r"new b\.txt")
    tui.quit()
