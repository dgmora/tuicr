//! Read-only PR context for a checkout review.
use super::local_git::{is_hex_object_id, run_git_probe};
use super::remote_comments::{RemoteCommentSide, RemoteReviewThread};
use super::traits::{ForgeBackend, PullRequestDetails, PullRequestInfo, PullRequestTarget};
use crate::error::{Result, TuicrError};
use crate::model::{DiffFile, DiffHunk};
use std::path::Path;

/// The forge side of a `--local` review and the checkout range it covers.
#[derive(Debug)]
pub(crate) struct LocalPrContext {
    pub(crate) info: PullRequestInfo,
    pub(crate) range: String,
}

pub(crate) fn fetch_local_pr(
    backend: &dyn ForgeBackend,
    target: PullRequestTarget,
    root: &Path,
) -> Result<LocalPrContext> {
    let mut info = backend.get_pull_request_info(target)?;
    if let Some(base_sha) = backend.resolve_diff_base_sha(&info.details) {
        info.details.base_sha = base_sha;
    }
    local_pr_context(root, info)
}

pub(crate) fn local_pr_context(root: &Path, info: PullRequestInfo) -> Result<LocalPrContext> {
    let range = local_pr_range(root, &info.details)?;
    Ok(LocalPrContext { info, range })
}

fn local_pr_range(root: &Path, pr: &PullRequestDetails) -> Result<String> {
    if !is_hex_object_id(&pr.head_sha) || !is_hex_object_id(&pr.base_sha) {
        return Err(TuicrError::Forge("Invalid PR revision".into()));
    }
    if run_git_probe(root, ["merge-base", "--is-ancestor", &pr.head_sha, "HEAD"]).is_err() {
        return Err(TuicrError::Forge(format!(
            "Check out PR #{} or a descendant of {} before using --local",
            pr.number, pr.head_sha
        )));
    }
    let base = super::local_merge_base(root, &pr.base_sha, &pr.head_sha).ok_or_else(|| {
        TuicrError::Forge(format!(
            "Fetch the PR base ({}) before using --local",
            pr.base_ref_name
        ))
    })?;
    Ok(format!("{base}..HEAD"))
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

fn checkout_delta(root: &Path, head: &str) -> Result<Vec<DiffFile>> {
    let patches = crate::vcs::git::raw::run_git_diff_without_lazy_fetch(
        root,
        &["--unified=0", "--inter-hunk-context=0", head, "--"],
    )?;
    if patches.is_empty() {
        return Ok(Vec::new());
    }
    crate::vcs::diff_parser::parse_file_patches(patches)
}

pub(crate) fn remap_threads(
    root: &Path,
    head: &str,
    files: &[DiffFile],
    threads: &mut [RemoteReviewThread],
) {
    if threads.is_empty() {
        return;
    }
    let delta = checkout_delta(root, head).ok();
    for thread in threads {
        let Some(line) = thread.line else { continue };
        let path = Path::new(&thread.path);
        let mut target = path;
        let mapped = match thread.side {
            RemoteCommentSide::Left => Some(line),
            RemoteCommentSide::Right => delta.as_ref().and_then(|changes| {
                let Some(change) = changes.iter().find(|f| f.old_path.as_deref() == Some(path))
                else {
                    return Some(line);
                };
                if change.is_binary || change.is_too_large {
                    return None;
                }
                target = change.new_path.as_deref()?;
                translate(line, &change.hunks)
            }),
        };
        // Reverted files and lines outside the cumulative patch have no
        // visible anchor. Keep them accessible via :comments all.
        thread.line = mapped.filter(|&n| {
            files.iter().any(|file| {
                file.display_path() == target
                    && file
                        .hunks
                        .iter()
                        .flat_map(|h| &h.lines)
                        .any(|l| match thread.side {
                            RemoteCommentSide::Right => l.new_lineno == Some(n),
                            RemoteCommentSide::Left => l.old_lineno == Some(n),
                        })
            })
        });
        if thread.line.is_none() {
            thread.is_outdated = true;
        } else {
            thread.path = target.to_string_lossy().into_owned();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
