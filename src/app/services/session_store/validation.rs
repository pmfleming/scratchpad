use super::model::{SessionPaneNode, SessionTab};
use std::{collections::HashSet, io};

fn valid_temp_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
pub(super) fn validate_tab(tab: &SessionTab) -> io::Result<()> {
    let buffers: HashSet<_> = tab.buffers.iter().map(|buffer| buffer.id).collect();
    let views: HashSet<_> = tab.views.iter().map(|view| view.id).collect();
    let snapshots: HashSet<_> = tab.buffers.iter().map(|buffer| &buffer.temp_id).collect();
    if snapshots.len() != tab.buffers.len() || snapshots.iter().any(|id| !valid_temp_id(id)) {
        return Err(invalid("invalid or duplicate document IDs"));
    }
    if buffers.is_empty()
        || buffers.len() != tab.buffers.len()
        || views.len() != tab.views.len()
        || !views.contains(&tab.active_view_id)
        || tab
            .views
            .iter()
            .any(|view| !buffers.contains(&view.buffer_id))
    {
        return Err(invalid("invalid document or view links"));
    }
    let mut leaves = HashSet::new();
    validate_pane(&tab.root_pane, &views, &mut leaves)?;
    if leaves != views {
        return Err(invalid("some views are missing from the layout"));
    }
    Ok(())
}
fn validate_pane(
    node: &SessionPaneNode,
    views: &HashSet<u64>,
    leaves: &mut HashSet<u64>,
) -> io::Result<()> {
    match node {
        SessionPaneNode::Leaf { view_id } => {
            if !views.contains(view_id) || !leaves.insert(*view_id) {
                return Err(invalid("missing or repeated view"));
            }
        }
        SessionPaneNode::Split {
            ratio,
            first,
            second,
            ..
        } => {
            if !ratio.is_finite() || !(0.0..=1.0).contains(ratio) {
                return Err(invalid("invalid split size"));
            }
            validate_pane(first, views, leaves)?;
            validate_pane(second, views, leaves)?;
        }
    }
    Ok(())
}
fn invalid(cause: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, cause.to_string())
}
