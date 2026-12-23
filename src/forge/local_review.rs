//! PR context for a checkout review.
use super::checkout_sync::{CheckoutSync, is_ancestor, pr_remote, sync_checkout};
use super::local_git::{is_hex_object_id, run_git_probe};
use super::remote_comments::{RemoteCommentSide, RemoteReviewThread};
use super::submit::{CommentAnchor, MappedComment, SubmitContext, UnmappableReason, map_comment};
use super::traits::{ForgeBackend, PullRequestDetails, PullRequestInfo, PullRequestTarget};
use crate::error::{Result, TuicrError};
use crate::model::{Comment, DiffFile, DiffHunk, LineRange, LineSide};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The forge side of a `--local` review and the checkout range it covers.
#[derive(Debug)]
pub(crate) struct LocalPrContext {
    pub(crate) info: PullRequestInfo,
    pub(crate) range: String,
    pub(crate) sync: CheckoutSync,
}

pub(crate) fn fetch_local_pr(
    backend: &dyn ForgeBackend,
    target: PullRequestTarget,
    root: &Path,
) -> Result<LocalPrContext> {
    let mut info = backend.get_pull_request_info(target)?;
    let sync = sync_published_head(root, &info)?;
    // After the fetch, so that git can answer instead of the forge.
    if let Some(base_sha) = backend.resolve_diff_base_sha(&info.details) {
        info.details.base_sha = base_sha;
    }
    synced_context(root, info, sync)
}

#[cfg(test)]
pub(crate) fn local_pr_context(root: &Path, info: PullRequestInfo) -> Result<LocalPrContext> {
    let sync = sync_published_head(root, &info)?;
    synced_context(root, info, sync)
}

/// May fast-forward the checkout, see [`sync_checkout`].
fn sync_published_head(root: &Path, info: &PullRequestInfo) -> Result<CheckoutSync> {
    let pr = &info.details;
    if !is_hex_object_id(&pr.head_sha) || !is_hex_object_id(&pr.base_sha) {
        return Err(TuicrError::Forge("Invalid PR revision".into()));
    }
    Ok(sync_checkout(root, pr))
}

fn synced_context(
    root: &Path,
    info: PullRequestInfo,
    sync: CheckoutSync,
) -> Result<LocalPrContext> {
    let base = local_pr_base(root, &info.details, &sync)?;
    Ok(LocalPrContext {
        range: format!("{base}..HEAD"),
        info,
        sync,
    })
}

fn local_pr_base(root: &Path, pr: &PullRequestDetails, sync: &CheckoutSync) -> Result<String> {
    let published = super::local_merge_base(root, &pr.base_sha, "HEAD").ok_or_else(|| {
        TuicrError::Forge(format!(
            "Fetch the PR base ({}) before using --local",
            pr.base_ref_name
        ))
    })?;
    let base = match sync {
        CheckoutSync::Behind { .. } => rebased_base(root, pr, &published).unwrap_or(published),
        _ => published,
    };
    if is_ancestor(root, "HEAD", &base) {
        let reason = sync.notice().map(|n| format!(": {n}")).unwrap_or_default();
        return Err(TuicrError::Forge(format!(
            "Check out PR #{} before using --local{reason}",
            pr.number
        )));
    }
    Ok(base)
}

/// A checkout rebased onto a newer base starts after the published merge base.
/// Diffing from there would show the base branch's own commits as the PR's.
fn rebased_base(root: &Path, pr: &PullRequestDetails, published: &str) -> Option<String> {
    let (remote, _) = pr_remote(root, pr)?;
    let tracking = format!("refs/remotes/{remote}/{}", pr.base_ref_name);
    let base = super::local_merge_base(root, &tracking, "HEAD")?;
    (is_ancestor(root, published, &base) && !is_ancestor(root, "HEAD", &base)).then_some(base)
}

// Zero-context hunks contain only replacements. Empty old ranges denote
// insertions *after* old_start. A replaced line has no reliable new anchor.
fn translate(line: u32, hunks: &[DiffHunk]) -> Option<u32> {
    let edits = hunks
        .iter()
        .map(|h| (h.old_start, h.old_count, h.new_count));
    shift(line, edits)
}

fn translate_back(line: u32, hunks: &[DiffHunk]) -> Option<u32> {
    let edits = hunks
        .iter()
        .map(|h| (h.new_start, h.new_count, h.old_count));
    shift(line, edits)
}

fn shift(line: u32, edits: impl Iterator<Item = (u32, u32, u32)>) -> Option<u32> {
    let mut mapped = i64::from(line);
    for (start, removed, added) in edits {
        if line < start || (removed == 0 && line == start) {
            break;
        }
        if line - start < removed {
            return None;
        }
        mapped += i64::from(added) - i64::from(removed);
    }
    mapped.try_into().ok()
}

/// How lines moved from one version of the files to another. `None` when git
/// could not compare them, which leaves no line with a known counterpart.
#[derive(Debug, Default)]
struct LineMap(Option<Vec<DiffFile>>);

impl LineMap {
    /// `versions` is what `git diff` compares: two commits, or one commit and
    /// the working tree.
    fn between(root: &Path, versions: &[&str]) -> Self {
        let mut args = vec!["--unified=0", "--inter-hunk-context=0"];
        args.extend(versions);
        args.push("--");
        let patches = crate::vcs::git::raw::run_git_diff_without_lazy_fetch(root, &args);
        Self(patches.ok().and_then(|patches| {
            if patches.is_empty() {
                return Some(Vec::new());
            }
            crate::vcs::diff_parser::parse_file_patches(patches).ok()
        }))
    }

    fn forward(&self, path: &Path, line: u32) -> Option<(PathBuf, u32)> {
        let changes = self.0.as_ref()?;
        let Some(change) = changes.iter().find(|f| f.old_path.as_deref() == Some(path)) else {
            return Some((path.to_path_buf(), line));
        };
        if change.is_binary || change.is_too_large {
            return None;
        }
        Some((change.new_path.clone()?, translate(line, &change.hunks)?))
    }

    fn backward(&self, path: &Path, line: u32) -> Option<(PathBuf, u32)> {
        let Some(change) = self.change_to(path)? else {
            return Some((path.to_path_buf(), line));
        };
        if change.is_binary || change.is_too_large {
            return None;
        }
        Some((
            change.old_path.clone()?,
            translate_back(line, &change.hunks)?,
        ))
    }

    fn backward_path(&self, path: &Path) -> Option<PathBuf> {
        match self.change_to(path)? {
            Some(change) => change.old_path.clone(),
            None => Some(path.to_path_buf()),
        }
    }

    fn change_to(&self, path: &Path) -> Option<Option<&DiffFile>> {
        let changes = self.0.as_ref()?;
        Some(changes.iter().find(|f| f.new_path.as_deref() == Some(path)))
    }
}

/// Where the lines of the published PR are in the reviewed checkout.
#[derive(Debug, Default)]
pub(crate) struct CheckoutLines {
    old: LineMap,
    new: LineMap,
}

impl CheckoutLines {
    /// `base` is the old side of the reviewed diff; its new side is the
    /// working tree.
    pub(crate) fn new(root: &Path, pr: &PullRequestDetails, base: &str) -> Self {
        Self {
            old: LineMap::between(root, &[&pr.base_sha, base]),
            new: LineMap::between(root, &[&pr.head_sha]),
        }
    }

    /// The same for the diff of one commit.
    fn of_commit(root: &Path, pr: &PullRequestDetails, commit: &str) -> Self {
        if !is_hex_object_id(commit) {
            return Self::default();
        }
        Self {
            old: LineMap::between(root, &[&pr.base_sha, &format!("{commit}^")]),
            new: LineMap::between(root, &[&pr.head_sha, commit]),
        }
    }

    /// Moves `threads` from their published anchors onto `files`, the
    /// reviewed diff.
    pub(crate) fn remap_threads(&self, files: &[DiffFile], threads: &mut [RemoteReviewThread]) {
        for thread in threads {
            let Some(line) = thread.line else { continue };
            let path = Path::new(&thread.path);
            let mapped = match thread.side {
                RemoteCommentSide::Left => {
                    let old_path = files
                        .iter()
                        .find(|file| file.display_path() == path)
                        .and_then(|file| file.old_path.as_deref())
                        .unwrap_or(path);
                    self.old
                        .forward(old_path, line)
                        .map(|(_, line)| (path.to_path_buf(), line))
                }
                RemoteCommentSide::Right => self.new.forward(path, line),
            };
            // Reverted files and lines outside the cumulative patch have no
            // visible anchor. Keep them accessible via :comments all.
            let visible = mapped.filter(|(target, n)| {
                files.iter().any(|file| {
                    file.display_path() == target
                        && file
                            .hunks
                            .iter()
                            .flat_map(|h| &h.lines)
                            .any(|l| match thread.side {
                                RemoteCommentSide::Right => l.new_lineno == Some(*n),
                                RemoteCommentSide::Left => l.old_lineno == Some(*n),
                            })
                })
            });
            match visible {
                Some((target, line)) => {
                    thread.line = Some(line);
                    thread.path = target.to_string_lossy().into_owned();
                }
                None => {
                    thread.line = None;
                    thread.is_outdated = true;
                }
            }
        }
    }
}

/// The published PR diff, on which the comments of a checkout review are
/// placed for submission.
pub(crate) struct PublishedDiff<'a> {
    root: &'a Path,
    pr: &'a PullRequestDetails,
    files: Vec<DiffFile>,
    checkout: &'a CheckoutLines,
    commits: HashMap<String, CheckoutLines>,
}

impl<'a> PublishedDiff<'a> {
    /// `None` when the checkout does not hold the published commits.
    pub(crate) fn new(
        root: &'a Path,
        pr: &'a PullRequestDetails,
        checkout: &'a CheckoutLines,
    ) -> Option<Self> {
        let patches = super::local_pr_diff(root, &pr.base_sha, &pr.head_sha)?;
        let files = if patches.is_empty() {
            Vec::new()
        } else {
            crate::vcs::diff_parser::parse_file_patches(patches).ok()?
        };
        Some(Self {
            root,
            pr,
            files,
            checkout,
            commits: HashMap::new(),
        })
    }

    /// Like [`map_comment`], for a comment on `file` of the reviewed checkout.
    pub(crate) fn map_comment(
        &mut self,
        comment: &Comment,
        anchor: CommentAnchor,
        file: &DiffFile,
        ctx: SubmitContext<'_>,
    ) -> MappedComment {
        let unmappable = |reason| MappedComment::Unmappable {
            comment: comment.clone(),
            file: file.display_path().clone(),
            reason,
        };
        let Some((path, side, moved, anchor)) = self.published_anchor(comment, anchor, file) else {
            return unmappable(UnmappableReason::Unpublished);
        };
        let published = self.files.iter().find(|f| match side {
            LineSide::Old => f.old_path.as_deref() == Some(path.as_path()),
            LineSide::New => *f.display_path() == path,
        });
        let Some(published) = published else {
            return unmappable(if self.head_has(&path) {
                UnmappableReason::LineNotInDiff
            } else {
                UnmappableReason::Unpublished
            });
        };
        match map_comment(&moved, anchor, published, ctx) {
            MappedComment::Unmappable { reason, .. } => unmappable(reason),
            inline => inline,
        }
    }

    fn published_anchor(
        &mut self,
        comment: &Comment,
        anchor: CommentAnchor,
        file: &DiffFile,
    ) -> Option<(PathBuf, LineSide, Comment, CommentAnchor)> {
        let lines = match &comment.commit_id {
            Some(commit) => self
                .commits
                .entry(commit.clone())
                .or_insert_with(|| CheckoutLines::of_commit(self.root, self.pr, commit)),
            None => self.checkout,
        };
        let mut moved = comment.clone();
        let (side, first, last) = match (anchor, comment.line_range) {
            (CommentAnchor::FileLevel, _) => {
                let path = lines.new.backward_path(file.display_path())?;
                return Some((path, LineSide::New, moved, anchor));
            }
            (CommentAnchor::Line { line, side }, _) => (side, line, line),
            (CommentAnchor::Range, Some(range)) => {
                (comment.side.unwrap_or_default(), range.start, range.end)
            }
            (CommentAnchor::Range, None) => return None,
        };
        let (map, reviewed_path) = match side {
            LineSide::Old => (
                &lines.old,
                file.old_path.as_ref().unwrap_or(file.display_path()),
            ),
            LineSide::New => (&lines.new, file.display_path()),
        };
        let (path, start) = map.backward(reviewed_path, first)?;
        // A range that lost or gained lines no longer covers the same code.
        for (line, expected) in (first..=last).zip(start..) {
            if map.backward(reviewed_path, line)?.1 != expected {
                return None;
            }
        }
        let anchor = match anchor {
            CommentAnchor::Line { side, .. } => CommentAnchor::Line { line: start, side },
            _ => {
                moved.line_range = Some(LineRange::new(start, start + (last - first)));
                anchor
            }
        };
        Some((path, side, moved, anchor))
    }

    fn head_has(&self, path: &Path) -> bool {
        let object = format!("{}:{}", self.pr.head_sha, path.display());
        run_git_probe(self.root, ["cat-file", "-e", &object]).is_ok()
    }

    pub(crate) fn has_commit(&self, commit: &str) -> bool {
        is_hex_object_id(commit) && is_ancestor(self.root, commit, &self.pr.head_sha)
    }
}

#[cfg(test)]
mod tests {
    use super::super::local_git::test_support::{git, init_repo};
    use super::super::traits::ForgeRepository;
    use super::*;

    fn commit(root: &Path, path: &str, content: &str) -> String {
        std::fs::write(root.join(path), content).unwrap();
        git(root, &["add", path]);
        git(root, &["commit", "-qm", path]);
        git(root, &["rev-parse", "HEAD"]).trim().to_string()
    }

    fn pull_request(base_sha: &str, head_sha: &str) -> PullRequestDetails {
        PullRequestDetails {
            repository: ForgeRepository::github("github.com", "octo", "demo"),
            number: 1,
            title: String::new(),
            url: String::new(),
            state: "OPEN".to_string(),
            is_draft: false,
            author: None,
            head_ref_name: "topic".to_string(),
            base_ref_name: "main".to_string(),
            head_sha: head_sha.to_string(),
            base_sha: base_sha.to_string(),
            body: String::new(),
            updated_at: None,
            closed: false,
            merged_at: None,
            diff_start_sha: None,
        }
    }

    #[test]
    fn should_start_a_rebased_checkout_at_the_base_it_was_rebased_onto() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_repo(root);
        git(root, &["checkout", "-qb", "main"]);
        let url = "https://github.com/octo/demo.git";
        git(root, &["remote", "add", "origin", url]);
        let old_base = commit(root, "base", "base\n");
        git(root, &["checkout", "-qb", "topic"]);
        let published = commit(root, "topic", "topic\n");
        git(root, &["checkout", "-q", "main"]);
        let new_base = commit(root, "newer", "newer\n");
        git(root, &["update-ref", "refs/remotes/origin/main", &new_base]);
        git(root, &["checkout", "-qB", "topic", "main"]);
        commit(root, "topic", "topic\n");

        let info = PullRequestInfo::from_details(pull_request(&old_base, &published));
        let context = local_pr_context(root, info).unwrap();

        assert!(matches!(context.sync, CheckoutSync::Behind { .. }));
        assert_eq!(context.range, format!("{new_base}..HEAD"));
    }

    #[test]
    fn shifts_surviving_lines_and_drops_replacements() {
        let hunk = |old_start, old_count, new_count| DiffHunk {
            old_start,
            old_count,
            new_count,
            new_start: 0,
            lines: vec![],
            header: String::new(),
        };
        let changes = [hunk(2, 0, 3), hunk(5, 2, 1), hunk(9, 1, 0)];
        assert_eq!(translate(2, &changes), Some(2));
        assert_eq!(translate(3, &changes), Some(6));
        assert_eq!(translate(5, &changes), None);
        assert_eq!(translate(6, &changes), None);
        assert_eq!(translate(7, &changes), Some(9));
        assert_eq!(translate(9, &changes), None);
        assert_eq!(translate(10, &changes), Some(11));
    }

    #[test]
    fn maps_lines_back_and_drops_the_ones_only_one_side_has() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_repo(root);
        let old = commit(root, "a.txt", "one\ntwo\nthree\nfour\n");
        git(root, &["mv", "a.txt", "b.txt"]);
        let new = commit(root, "b.txt", "zero\none\nTWO\nthree\n");
        let map = LineMap::between(root, &[&old, &new]);
        let back = |line| map.backward(Path::new("b.txt"), line);
        let a = |line| Some((PathBuf::from("a.txt"), line));

        assert_eq!(back(1), None);
        assert_eq!(back(2), a(1));
        assert_eq!(back(3), None);
        assert_eq!(back(4), a(3));
        assert_eq!(
            map.forward(Path::new("a.txt"), 3),
            Some((PathBuf::from("b.txt"), 4))
        );
        assert_eq!(
            map.backward(Path::new("other.txt"), 9),
            Some((PathBuf::from("other.txt"), 9))
        );
    }
}
