use super::super::*;
use crate::forge::local_git::test_support::{git, init_repo};
use crate::forge::traits::{ForgeRepository, PullRequestDetails, PullRequestInfo};
use crate::forge::{LocalPrContext, local_pr_context};
use crate::persistence::storage::load_session;

struct TestReviewsDir {
    _dir: tempfile::TempDir,
}

impl TestReviewsDir {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        crate::persistence::storage::set_test_reviews_dir(Some(dir.path().to_path_buf()));
        Self { _dir: dir }
    }
}

impl Drop for TestReviewsDir {
    fn drop(&mut self) {
        crate::persistence::storage::set_test_reviews_dir(None);
    }
}

struct Checkout {
    dir: tempfile::TempDir,
    details: PullRequestDetails,
}

impl Checkout {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        init_repo(dir.path());
        git(dir.path(), &["checkout", "-qb", "topic"]);
        let mut checkout = Self {
            dir,
            details: PullRequestDetails {
                repository: ForgeRepository::github("ghe.invalid", "agavra", "tuicr"),
                number: 125,
                title: "Forge".to_string(),
                url: "https://ghe.invalid/agavra/tuicr/pull/125".to_string(),
                state: "OPEN".to_string(),
                is_draft: false,
                author: None,
                head_ref_name: "topic".to_string(),
                base_ref_name: "main".to_string(),
                head_sha: String::new(),
                base_sha: String::new(),
                body: String::new(),
                updated_at: None,
                closed: false,
                merged_at: None,
                diff_start_sha: None,
            },
        };
        checkout.details.base_sha = checkout.commit("changed.txt", "base\n");
        checkout.commit("stable.txt", "stable\n");
        checkout.details.head_sha = checkout.commit("changed.txt", "base\npublished\n");
        checkout
    }

    fn git(&self, args: &[&str]) -> String {
        git(self.dir.path(), args).trim().to_string()
    }

    fn write(&self, path: &str, content: &str) {
        std::fs::write(self.dir.path().join(path), content).unwrap();
    }

    fn commit(&self, path: &str, content: &str) -> String {
        self.write(path, content);
        self.git(&["add", path]);
        self.git(&["commit", "-qm", path]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn context(&self) -> LocalPrContext {
        let info = PullRequestInfo::from_details(self.details.clone());
        local_pr_context(self.dir.path(), info).unwrap()
    }

    fn open(&self) -> App {
        let vcs = crate::vcs::detect_vcs_in(
            self.dir.path(),
            GitBackendPreference::Libgit2,
            VcsOpenOptions::default().diff_options(),
        )
        .unwrap();
        App::from_local_pr(
            self.context(),
            vcs,
            Theme::dark(),
            None,
            false,
            startup_options(),
        )
        .unwrap()
    }
}

fn startup_options() -> AppStartupOptions<'static> {
    AppStartupOptions {
        include_untracked: true,
        staged_markers: false,
        revisions: None,
        working_tree: false,
        path_filter: None,
        file_path: None,
        all_files: false,
        forge_backend_options: ForgeBackendOptions::default(),
        pr_comments_visibility: None,
        git_backend_preference: GitBackendPreference::Libgit2,
        diff_whitespace_mode: DiffWhitespaceMode::Normal,
        commit_selection: CommitSelectionStart::All,
        pr_target: None,
        pr_current_branch: false,
        pr_local: true,
        repo_url_override: None,
        stdin_diff: None,
    }
}

fn note(content: &str) -> Comment {
    Comment::new(content.to_string(), CommentType::from_id("note"), None)
}

fn review_everything(app: &mut App) {
    app.session.review_comments.push(note("review note"));
    let changed = app
        .session
        .get_file_mut(&PathBuf::from("changed.txt"))
        .unwrap();
    changed.add_file_comment(note("file note"));
    changed.add_line_comment(2, note("line note"));
    for file in &app.diff_files {
        app.session
            .get_file_mut(file.display_path())
            .unwrap()
            .toggle_diff_reviewed(file.content_hash);
    }
    app.save_current_session_merging_external().unwrap();
}

fn assert_review_kept_and_changed_file_unmarked(app: &App) {
    let changed = &app.session.files[Path::new("changed.txt")];
    assert_eq!(app.session.review_comments[0].content, "review note");
    assert_eq!(changed.file_comments[0].content, "file note");
    assert_eq!(changed.line_comments[&2][0].content, "line note");
    assert!(!app.session.is_file_reviewed(&PathBuf::from("changed.txt")));
    assert!(app.session.is_file_reviewed(&PathBuf::from("stable.txt")));
}

#[test]
fn should_move_the_review_onto_new_commits_when_reloading() {
    let _reviews = TestReviewsDir::new();
    let checkout = Checkout::new();
    let mut app = checkout.open();
    review_everything(&mut app);
    let previous_path = app.session_path.clone().unwrap();
    let mut range = app.session.commit_range.clone().unwrap();

    range.push(checkout.commit("changed.txt", "base\npublished\nlocal\n"));
    app.refresh_revision_range().unwrap();

    assert_review_kept_and_changed_file_unmarked(&app);
    assert_eq!(app.session.commit_range, Some(range.clone()));
    assert_eq!(app.diff_source, DiffSource::StagedUnstagedAndCommits(range));
    let path = app.session_path.clone().unwrap();
    assert_ne!(path, previous_path);
    assert!(!previous_path.exists());
    assert_eq!(load_session(&path).unwrap().comment_count(), 3);
}

#[test]
fn should_keep_the_commit_selection_when_only_the_pr_details_changed() {
    let _reviews = TestReviewsDir::new();
    let mut checkout = Checkout::new();
    let unpublished = checkout.commit("changed.txt", "base\npublished\nlocal\n");
    let mut app = checkout.open();
    review_everything(&mut app);
    app.commit_selection_range = Some((2, 2));

    checkout.details.head_sha = unpublished;
    checkout.details.title = "Renamed".to_string();
    app.finish_local_pr_refresh(checkout.context());

    assert_eq!(app.commit_selection_range, Some((2, 2)));
    assert_eq!(app.local_pr().unwrap().title, "Renamed");
    assert_eq!(app.session.comment_count(), 3);
}

#[test]
fn should_not_apply_a_landed_refresh_while_a_comment_is_being_written() {
    let _reviews = TestReviewsDir::new();
    let mut checkout = Checkout::new();
    let mut app = checkout.open();
    checkout.details.title = "Renamed".to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    app.local_pr_refresh = Some(LocalPrRefresh {
        started_at: Instant::now(),
        repeat: false,
        rx,
    });
    tx.send(Ok(checkout.context())).unwrap();

    app.input_mode = InputMode::Comment;
    app.poll_local_pr_refresh();
    assert_eq!(app.local_pr().unwrap().title, "Forge");

    app.input_mode = InputMode::Normal;
    app.poll_local_pr_refresh();
    assert_eq!(app.local_pr().unwrap().title, "Renamed");
}

#[test]
fn should_refresh_again_when_a_reload_was_requested_during_a_refresh() {
    let _reviews = TestReviewsDir::new();
    let checkout = Checkout::new();
    let mut app = checkout.open();
    let (tx, rx) = std::sync::mpsc::channel();
    app.local_pr_refresh = Some(LocalPrRefresh {
        started_at: Instant::now(),
        repeat: false,
        rx,
    });

    app.spawn_local_pr_refresh();
    tx.send(Ok(checkout.context())).unwrap();
    app.poll_local_pr_refresh();

    assert!(app.local_pr_refresh.is_some_and(|refresh| !refresh.repeat));
}

#[test]
fn should_continue_the_branch_review_when_reopening_on_new_commits() {
    let _reviews = TestReviewsDir::new();
    let checkout = Checkout::new();
    let mut app = checkout.open();
    review_everything(&mut app);
    let previous_id = app.session.id.clone();
    let mut range = app.session.commit_range.clone().unwrap();

    range.push(checkout.commit("changed.txt", "base\npublished\nlocal\n"));
    let reopened = checkout.open();

    assert_review_kept_and_changed_file_unmarked(&reopened);
    assert_eq!(reopened.session.commit_range, Some(range));
    assert_ne!(reopened.session.id, previous_id);
}

#[test]
fn should_open_a_fresh_review_on_new_commits_of_a_detached_checkout() {
    let _reviews = TestReviewsDir::new();
    let checkout = Checkout::new();
    checkout.git(&["checkout", "-q", "--detach"]);
    review_everything(&mut checkout.open());

    checkout.commit("changed.txt", "base\npublished\nlocal\n");

    assert_eq!(checkout.open().session.comment_count(), 0);
}
