//! PR context for a checkout review.
use super::checkout_sync::{CheckoutSync, is_ancestor, pr_remote, sync_checkout};
use super::local_git::is_hex_object_id;
use super::remote_comments::{RemoteCommentSide, RemoteReviewThread};
use super::traits::{ForgeBackend, PullRequestDetails, PullRequestInfo, PullRequestTarget};
use crate::error::{Result, TuicrError};
use crate::model::{DiffFile, DiffHunk};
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
    let mut mapped = i64::from(line);
    for h in hunks {
        if line < h.old_start || (h.old_count == 0 && line == h.old_start) {
            break;
        }
        if line - h.old_start < h.old_count {
            return None;
        }
        mapped += i64::from(h.new_count) - i64::from(h.old_count);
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
}
