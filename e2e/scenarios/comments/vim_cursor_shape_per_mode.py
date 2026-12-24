#!/usr/bin/env python3
# With `comment_vim = true` tuicr sets the terminal cursor from its comment editor's mode: a bar in Insert, a block in
# Normal and Visual, and the terminal's own shape again once the comment box closes.
from e2e import TUICR_BIN, Scenario, because, repos, scenario, ttyrelay, wait_cmd

DEFAULT, BLOCK, BAR = 0, 2, 6


@scenario
def main(s: Scenario) -> None:
    repo = repos.git_repo(s.dir / "repo")
    repos.write(s.dir / "config" / "tuicr" / "config.toml", "comment_vim = true\n")
    log = s.dir / "relay.jsonl"
    tui = s.start_cmd(ttyrelay.argv(log, TUICR_BIN, "--no-update-check", "-r", "HEAD~2..HEAD"), cwd=repo, keep=True)

    def wait_styles(what: str, *styles: int) -> None:
        with because(f"{what}: want cursor shapes {list(styles)}, got {ttyrelay.cursor_styles(log)}"):
            wait_cmd(10, lambda: ttyrelay.cursor_styles(log) == list(styles))

    tui.wait_for("Files · 0/8").keys("Escape")
    tui.cursor_on("4 ▌ second line")
    tui.keys("c").wait_for("INSERT")
    wait_styles("no bar cursor in Insert mode", BAR)
    tui.keys("keepme").keys("Escape").wait_for("NORMAL")
    wait_styles("no block cursor in Normal mode", BAR, BLOCK)
    tui.keys("v").wait_for("VISUAL")
    tui.keys("Escape").wait_for("NORMAL")
    tui.keys("i").wait_for("INSERT")
    wait_styles("no bar cursor back in Insert mode", BAR, BLOCK, BAR)
    tui.keys("Escape").keys("Enter").keys("Enter").wait_gone("Esc:normal")
    wait_styles("saving did not give the terminal its cursor back", BAR, BLOCK, BAR, BLOCK, DEFAULT)

    tui.keys("c").wait_for("INSERT")
    tui.keys("Escape").keys(":q").keys("Enter").wait_gone("Esc:normal")
    wait_styles(
        "discarding did not give the terminal its cursor back", BAR, BLOCK, BAR, BLOCK, DEFAULT, BAR, BLOCK, DEFAULT
    )
    tui.quit()
