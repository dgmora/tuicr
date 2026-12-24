#!/usr/bin/env python3
# config.toml `focus_edge_command`: a focus action with no panel left to move to runs the command with `{direction}`
# replaced, so the same keys can leave tuicr for a tmux or zellij pane. In popups, visual mode and prompts it runs the
# command without moving focus behind them. A failing or hanging command warns on the status bar.
from e2e import Scenario, repos, scenario, wait_cmd

KEYS = """\
[keys.global]
"<C-h>" = "focus-left"
"<F2>" = "focus-right"
"""

HELP = "Esc to close"


@scenario
def main(s: Scenario) -> None:
    repo = repos.git_repo(s.dir / "repo")
    config = s.dir / "config" / "tuicr" / "config.toml"
    log = s.dir / "edge.log"

    def ran(*directions: str) -> None:
        def logged() -> bool:
            return log.exists() and log.read_text().split() == list(directions)

        wait_cmd(5, logged)

    repos.write(config, f"focus_edge_command = \"echo {{direction}} >> '{log}'\"\n{KEYS}")
    tui = s.start("-r", "HEAD~1..HEAD", cwd=repo, keep=True)
    tui.wait_for("Files · 0/")

    tui.keys(";h")  # diff -> file list
    tui.keys(";h")
    ran("left")
    tui.keys(";l")  # file list -> diff
    tui.keys(";l")
    ran("left", "right")
    tui.keys(";k")
    ran("left", "right", "up")
    tui.keys(";j")
    ran("left", "right", "up", "down")

    tui.keys("?").wait_for(HELP)
    tui.keys("C-h")
    ran("left", "right", "up", "down", "left")
    tui.keys("Escape").wait_gone(HELP)
    tui.keys(";l")  # focus stayed on the diff behind the popup, so this is still its right edge
    ran("left", "right", "up", "down", "left", "right")

    tui.keys("}", "j", "j", "V").wait_for("VISUAL")
    tui.keys("C-h")
    ran("left", "right", "up", "down", "left", "right", "left")
    tui.wait_for("VISUAL")
    tui.keys("Escape").wait_gone("VISUAL")

    tui.keys(";h", "/", "zz").wait_for("zz")
    tui.keys("F2")
    ran("left", "right", "up", "down", "left", "right", "left", "right")
    tui.keys("Escape").wait_gone("zz")
    tui.keys(";h")  # focus stayed on the file list behind the prompt, so this is still its left edge
    ran("left", "right", "up", "down", "left", "right", "left", "right", "left")
    tui.quit()

    repos.write(config, 'focus_edge_command = "exit 3"\n')
    tui = s.start("-r", "HEAD~1..HEAD", cwd=repo, keep=True)
    tui.wait_for("Files · 0/")
    tui.keys(";j").wait_for("focus_edge_command failed")
    tui.quit()

    repos.write(config, 'focus_edge_command = "sleep 30"\n')
    tui = s.start("-r", "HEAD~1..HEAD", cwd=repo, keep=True)
    tui.wait_for("Files · 0/")
    tui.keys(";j").keys("?")  # typed while the command hangs: handled once it times out
    tui.wait_for("focus_edge_command timed out after 1s")
    tui.wait_for(HELP)
    tui.keys("Escape").wait_gone(HELP)
    tui.quit()
