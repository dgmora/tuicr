//! Brings a checkout up to the published head of its pull request.
use std::path::Path;

use super::local_git::{commit_present, run_git_probe};
use super::traits::PullRequestDetails;
use crate::process::{CommandOutputResult, run_command_output_with_env};

/// How the checkout relates to the published head after [`sync_checkout`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CheckoutSync {
    /// The checkout already holds every published commit.
    Current,
    FastForwarded {
        commits: usize,
    },
    /// The checkout was left alone and lacks `commits` published commits.
    Behind {
        commits: usize,
        reason: String,
    },
    FetchFailed(String),
}

impl CheckoutSync {
    pub(crate) fn notice(&self) -> Option<String> {
        let counted = |n: usize, noun: &str| format!("{n} {noun}{}", if n == 1 { "" } else { "s" });
        match self {
            Self::Current => None,
            Self::FastForwarded { commits } => Some(format!(
                "Fast-forwarded to {}",
                counted(*commits, "new remote commit")
            )),
            Self::Behind { commits, reason } => Some(format!(
                "Remote has {} not in your checkout ({reason})",
                counted(*commits, "commit")
            )),
            Self::FetchFailed(error) => {
                Some(format!("Could not fetch the published commits: {error}"))
            }
        }
    }
}

/// Fetches the published head when it is missing, then fast-forwards the PR's
/// branch to it. Any other relation leaves the branch and the files alone.
pub(crate) fn sync_checkout(root: &Path, pr: &PullRequestDetails) -> CheckoutSync {
    let head = pr.head_sha.as_str();
    if !commit_present(root, head)
        && let Err(error) = fetch_head(root, pr)
    {
        return CheckoutSync::FetchFailed(error);
    }
    if is_ancestor(root, head, "HEAD") {
        return CheckoutSync::Current;
    }
    let commits = run_git_probe(root, ["rev-list", "--count", &format!("HEAD..{head}")])
        .ok()
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or_default();
    let behind = |reason: String| CheckoutSync::Behind { commits, reason };
    if !is_ancestor(root, "HEAD", head) {
        return behind("diverged".to_string());
    }
    if !on_pr_branch(root, pr) {
        return behind(format!("{} is not checked out", pr.head_ref_name));
    }
    match run_git(root, &["merge", "--ff-only", "--no-autostash", head]) {
        Ok(_) => CheckoutSync::FastForwarded { commits },
        Err(error) => behind(format!("cannot fast-forward: {}", one_line(&error.stderr))),
    }
}

pub(crate) fn is_ancestor(root: &Path, ancestor: &str, descendant: &str) -> bool {
    run_git_probe(root, ["merge-base", "--is-ancestor", ancestor, descendant]).is_ok()
}

/// The remote of `root` that hosts the PR, or its first remote when only a
/// fork is configured.
pub(crate) fn pr_remote(root: &Path, pr: &PullRequestDetails) -> Option<(String, bool)> {
    let remotes = super::remotes(root);
    let hosts_pr =
        |url: &str| super::parse_any_remote_url(url).is_some_and(|parsed| parsed == pr.repository);
    remotes
        .iter()
        .find(|(_, url)| hosts_pr(url))
        .map(|(name, _)| (name.clone(), true))
        .or_else(|| remotes.first().map(|(name, _)| (name.clone(), false)))
}

fn fetch_head(root: &Path, pr: &PullRequestDetails) -> Result<(), String> {
    let (remote, hosts_pr) = pr_remote(root, pr).ok_or("the checkout has no remote")?;
    let published_ref = hosts_pr
        .then(|| pr.repository.kind.pull_request_head_ref(pr.number))
        .flatten();
    let source = match published_ref {
        Some(name) => name,
        None if pr.head_ref_name.starts_with("refs/") => pr.head_ref_name.clone(),
        None => format!("refs/heads/{}", pr.head_ref_name),
    };
    // The name comes from the forge: `<src>:<dst>` would move a local ref.
    if source.contains(':') {
        return Err(format!("unexpected branch name {}", pr.head_ref_name));
    }
    // `--refmap=` keeps the result in FETCH_HEAD, out of tracking refs.
    run_git(
        root,
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "--refmap=",
            &remote,
            &source,
        ],
    )
    .map_err(|error| one_line(&error.stderr))?;
    commit_present(root, &pr.head_sha)
        .then_some(())
        .ok_or_else(|| format!("{source} on {remote} does not hold the published head"))
}

/// Whether the checked-out branch is the PR's own. The base branch never
/// counts: a fork's PR branch may share its name.
fn on_pr_branch(root: &Path, pr: &PullRequestDetails) -> bool {
    let Ok(branch) = run_git_probe(root, ["symbolic-ref", "--short", "--quiet", "HEAD"]) else {
        return false;
    };
    let branch = branch.trim();
    if branch == pr.base_ref_name {
        return false;
    }
    if branch == pr.head_ref_name {
        return true;
    }
    let Ok(upstream) = run_git_probe(root, ["config", &format!("branch.{branch}.merge")]) else {
        return false;
    };
    let upstream = upstream.trim();
    upstream == format!("refs/heads/{}", pr.head_ref_name)
        || pr
            .repository
            .kind
            .pull_request_head_ref(pr.number)
            .is_some_and(|name| upstream == name)
}

/// Runs git without letting it, or ssh, prompt over the TUI.
fn run_git(root: &Path, args: &[&str]) -> CommandOutputResult<String> {
    run_command_output_with_env(
        "git",
        Some(root),
        args,
        &[
            ("GIT_TERMINAL_PROMPT", "0"),
            ("SSH_ASKPASS_REQUIRE", "force"),
        ],
    )
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::super::local_git::test_support::{git, init_repo};
    use super::super::traits::ForgeRepository;
    use super::*;

    struct Fixture {
        dir: tempfile::TempDir,
        pr: PullRequestDetails,
    }

    impl Fixture {
        /// `remote` has one published commit more than the checkout, which is
        /// on `branch`.
        fn new(branch: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let remote = dir.path().join("remote");
            std::fs::create_dir(&remote).unwrap();
            init_repo(&remote);
            git(&remote, &["checkout", "-qb", "topic"]);
            commit(&remote, "one\n");
            let url = "https://github.com/octo/demo.git";
            let root = dir.path().join("checkout");
            git(
                dir.path(),
                &["clone", "-q", remote.to_str().unwrap(), "checkout"],
            );
            git(&root, &["config", "user.email", "test@example.com"]);
            git(&root, &["config", "user.name", "test"]);
            git(&root, &["config", "commit.gpgsign", "false"]);
            git(&root, &["remote", "set-url", "origin", url]);
            let instead = format!("url.{}.insteadOf", remote.display());
            git(&root, &["config", &instead, url]);
            if branch != "topic" {
                git(&root, &["checkout", "-qb", branch, "--no-track"]);
            }
            let head_sha = commit(&remote, "one\ntwo\n");
            for name in ["refs/pull/1/head", "refs/heads/main"] {
                git(&remote, &["update-ref", name, &head_sha]);
            }
            let pr = PullRequestDetails {
                repository: ForgeRepository::github("github.com", "octo", "demo"),
                number: 1,
                title: String::new(),
                url: String::new(),
                state: "OPEN".to_string(),
                is_draft: false,
                author: None,
                head_ref_name: "topic".to_string(),
                base_ref_name: "main".to_string(),
                head_sha,
                base_sha: String::new(),
                body: String::new(),
                updated_at: None,
                closed: false,
                merged_at: None,
                diff_start_sha: None,
            };
            Self { dir, pr }
        }

        fn root(&self) -> std::path::PathBuf {
            self.dir.path().join("checkout")
        }

        fn sync(&self) -> CheckoutSync {
            sync_checkout(&self.root(), &self.pr)
        }

        fn head(&self) -> String {
            git(&self.root(), &["rev-parse", "HEAD"]).trim().to_string()
        }
    }

    fn commit(root: &Path, content: &str) -> String {
        std::fs::write(root.join("file.txt"), content).unwrap();
        git(root, &["add", "file.txt"]);
        git(root, &["commit", "-qm", "change"]);
        git(root, &["rev-parse", "HEAD"]).trim().to_string()
    }

    #[test]
    fn should_fast_forward_the_pr_branch_and_keep_unrelated_edits() {
        let fixture = Fixture::new("topic");
        std::fs::write(fixture.root().join("other.txt"), "mine\n").unwrap();
        let tracking = git(&fixture.root(), &["rev-parse", "origin/topic"]);

        assert_eq!(fixture.sync(), CheckoutSync::FastForwarded { commits: 1 });

        assert_eq!(fixture.head(), fixture.pr.head_sha);
        assert!(fixture.root().join("other.txt").exists());
        assert_eq!(
            git(&fixture.root(), &["rev-parse", "origin/topic"]),
            tracking
        );
        assert_eq!(fixture.sync(), CheckoutSync::Current);
    }

    #[test]
    fn should_leave_the_branch_when_it_would_overwrite_an_edit() {
        let fixture = Fixture::new("topic");
        let before = fixture.head();
        std::fs::write(fixture.root().join("file.txt"), "mine\n").unwrap();

        let sync = fixture.sync();

        assert!(
            matches!(&sync, CheckoutSync::Behind { commits: 1, reason } if reason.contains("file.txt")),
            "{sync:?}"
        );
        assert_eq!(fixture.head(), before);
        let content = std::fs::read_to_string(fixture.root().join("file.txt")).unwrap();
        assert_eq!(content, "mine\n");
    }

    #[test]
    fn should_leave_a_diverged_branch() {
        let fixture = Fixture::new("topic");
        let local = commit(&fixture.root(), "rewritten\n");

        assert_eq!(
            fixture.sync().notice().as_deref(),
            Some("Remote has 1 commit not in your checkout (diverged)")
        );
        assert_eq!(fixture.head(), local);
    }

    #[test]
    fn should_only_fast_forward_the_branch_of_the_pr() {
        for branch in ["main", "unrelated"] {
            let fixture = Fixture::new(branch);
            let before = fixture.head();

            assert!(
                matches!(fixture.sync(), CheckoutSync::Behind { commits: 1, .. }),
                "{branch}"
            );
            assert_eq!(fixture.head(), before, "{branch}");
        }
    }

    #[test]
    fn should_not_fast_forward_the_base_branch_when_the_pr_branch_shares_its_name() {
        let mut fixture = Fixture::new("main");
        fixture.pr.head_ref_name = "main".to_string();
        let before = fixture.head();

        assert!(matches!(fixture.sync(), CheckoutSync::Behind { .. }));
        assert_eq!(fixture.head(), before);
    }

    #[test]
    fn should_fast_forward_a_renamed_branch_that_tracks_the_pr() {
        let fixture = Fixture::new("review-1");
        git(
            &fixture.root(),
            &["config", "branch.review-1.merge", "refs/pull/1/head"],
        );

        assert_eq!(fixture.sync(), CheckoutSync::FastForwarded { commits: 1 });
    }

    #[test]
    fn should_report_a_failed_fetch() {
        let fixture = Fixture::new("topic");
        let before = fixture.head();
        std::fs::remove_dir_all(fixture.dir.path().join("remote")).unwrap();

        assert!(matches!(fixture.sync(), CheckoutSync::FetchFailed(_)));
        assert_eq!(fixture.head(), before);
    }

    #[test]
    fn should_reject_a_branch_name_that_is_a_refspec() {
        let mut fixture = Fixture::new("topic");
        git(
            &fixture.root(),
            &["remote", "set-url", "origin", "https://github.com/me/fork"],
        );
        fixture.pr.head_ref_name = "topic:refs/heads/topic".to_string();

        assert_eq!(
            fixture.sync(),
            CheckoutSync::FetchFailed("unexpected branch name topic:refs/heads/topic".to_string())
        );
    }
}
