use agentctl_types::StatusCheck;
use anodized::spec;
use zellij_plugin_kit::core::popup::{Expansion, Item, Kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Focus,
    ClosePane,
    RemoveCheck,
    Remove { delete_branch: bool, force: bool },
    NewWorktree,
}

impl Action {
    const ALL: [Action; 8] = [
        Action::Focus,
        Action::ClosePane,
        Action::RemoveCheck,
        Action::Remove { delete_branch: false, force: false },
        Action::Remove { delete_branch: true, force: false },
        Action::Remove { delete_branch: false, force: true },
        Action::Remove { delete_branch: true, force: true },
        Action::NewWorktree,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Action::Focus => "focus",
            Action::ClosePane => "close_pane",
            Action::RemoveCheck => "remove_check",
            Action::Remove { delete_branch: false, force: false } => "remove",
            Action::Remove { delete_branch: true, force: false } => "remove_branch",
            Action::Remove { delete_branch: false, force: true } => "force_remove",
            Action::Remove { delete_branch: true, force: true } => "force_remove_branch",
            Action::NewWorktree => "new_worktree",
        }
    }

    #[spec(ensures: |ref action| action.is_none_or(|action| action.id() == id))]
    pub fn from_id(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::Focus => "Focus",
            Action::ClosePane => "Close pane",
            Action::RemoveCheck => "Remove worktree...",
            Action::Remove { delete_branch: false, force: false } => "Remove worktree",
            Action::Remove { delete_branch: true, force: false } => "Remove worktree + delete branch",
            Action::Remove { delete_branch: false, force: true } => "Force remove worktree",
            Action::Remove { delete_branch: true, force: true } => "Force remove + delete branch",
            Action::NewWorktree => "New worktree",
        }
    }

    /// worktree の削除だけは、先に状態を調べてから確認を挟む。
    fn kind(self) -> Kind {
        match self {
            Action::RemoveCheck => Kind::Query { token: self.id().to_string() },
            Action::NewWorktree => Kind::Input { prefill: String::new() },
            Action::Remove { .. } => Kind::Confirm,
            Action::Focus | Action::ClosePane => Kind::Run,
        }
    }

    pub fn item(self) -> Item {
        Item::new(self.id(), self.label(), self.kind())
    }
}

/// 新しい worktree のブランチ名。空と、オプションに読まれる `-` 始まりは受けない。
#[spec(
    ensures: |ref result| match result {
        Ok(name) => !name.is_empty() && !name.starts_with('-') && *name == name.trim() && branch.contains(*name),
        Err(reason) => !reason.is_empty() && (branch.trim().is_empty() || branch.trim().starts_with('-')),
    },
)]
pub fn validate_branch(branch: &str) -> Result<&str, String> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err("branch name is empty".into());
    }
    if branch.starts_with('-') {
        return Err("branch name must not start with `-`".into());
    }
    Ok(branch)
}

#[spec(
    ensures: |ref choices| {
        let risky = check.dirty || check.branch_merged == Some(false);
        let forced = choices.items.iter().filter(|item| item.id.starts_with("force_")).count();
        [
            choices.items.len() == if risky { 4 } else { 2 },
            forced == if risky { 2 } else { 0 },
            choices.notes.iter().any(|note| note.starts_with("dirty")) == check.dirty,
            choices.notes.iter().any(|note| note == "branch not merged") == (check.branch_merged == Some(false)),
        ]
        .iter()
        .all(|ok| *ok)
    },
)]
pub fn removal_choices(check: &StatusCheck) -> Expansion {
    let not_merged = check.branch_merged == Some(false);
    let mut notes = Vec::new();
    if check.dirty {
        notes.push(format!("dirty: {} file(s)", check.files.len()));
        notes.extend(check.files.iter().take(5).map(|f| format!("  {f}")));
        if check.files.len() > 5 {
            notes.push(format!("  ... +{}", check.files.len() - 5));
        }
    }
    if not_merged {
        notes.push("branch not merged".to_string());
    }
    let forces: &[bool] = if check.dirty || not_merged { &[false, true] } else { &[false] };
    let items =
        forces.iter().flat_map(|&force| [false, true].map(|delete_branch| Action::Remove { delete_branch, force }.item())).collect();
    Expansion { notes, items }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_round_trip() {
        for action in Action::ALL {
            assert_eq!(Action::from_id(action.id()), Some(action));
        }
        let mut ids: Vec<&str> = Action::ALL.iter().map(|a| a.id()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), Action::ALL.len());
        assert_eq!(Action::from_id("nope"), None);
    }

    #[test]
    fn a_branch_name_is_trimmed_and_an_empty_or_dash_leading_one_is_refused() {
        assert_eq!(validate_branch("  feat/x "), Ok("feat/x"));
        assert_eq!(validate_branch("a-b"), Ok("a-b"));
        for branch in ["", "   ", "-x", "  --force", "-"] {
            assert!(validate_branch(branch).is_err(), "{branch:?}");
        }
    }

    #[test]
    fn a_clean_merged_worktree_offers_only_plain_removal_and_a_dirty_or_unmerged_one_adds_force() {
        let labels = |check: &StatusCheck| removal_choices(check).items.into_iter().map(|i| i.label).collect::<Vec<_>>();
        let clean = StatusCheck { branch_merged: Some(true), ..StatusCheck::default() };
        assert_eq!(labels(&clean), ["Remove worktree", "Remove worktree + delete branch"]);
        assert_eq!(labels(&StatusCheck::default()).len(), 2, "no branch to judge");
        let unmerged = StatusCheck { branch_merged: Some(false), ..StatusCheck::default() };
        assert_eq!(labels(&unmerged).len(), 4);
        assert_eq!(removal_choices(&unmerged).notes, ["branch not merged"]);
        let dirty = StatusCheck { dirty: true, files: vec!["a".into()], ..StatusCheck::default() };
        assert_eq!(
            labels(&dirty),
            ["Remove worktree", "Remove worktree + delete branch", "Force remove worktree", "Force remove + delete branch"]
        );
        assert_eq!(removal_choices(&dirty).notes, ["dirty: 1 file(s)", "  a"]);
    }

    #[test]
    fn a_dirty_worktree_lists_at_most_five_files_and_counts_the_rest() {
        let files: Vec<String> = (1..=7).map(|n| format!("f{n}")).collect();
        let notes = removal_choices(&StatusCheck { dirty: true, files, ..StatusCheck::default() }).notes;
        assert_eq!(notes.len(), 1 + 5 + 1);
        assert_eq!(notes[0], "dirty: 7 file(s)");
        assert_eq!(notes[5], "  f5");
        assert_eq!(notes[6], "  ... +2");
    }
}
