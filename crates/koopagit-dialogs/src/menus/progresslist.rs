//! The Action/Path progress list's context menu
//! (`CGitProgressList::OnContextMenu`, `GitProgressList.cpp:864-923`).

use super::{Entry, Menu};

menu_actions! {
    pub enum ProgressListAction {
        ShowLog = 1,
        Open = 2,
        OpenWith = 3,
        Explore = 4,
        Copy = 5,
    }
}

/// What the menu needs to know about one selected row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgressRow {
    /// The row's action is Added, Reverted or Resolved.
    pub file_action: bool,
    /// The path is a folder in the work tree.
    pub is_dir: bool,
}

/// The menu for the selected rows: none while the job runs or with nothing
/// selected; the file entries for exactly one file row; "Copy to clipboard" last.
pub fn menu(running: bool, selected: &[ProgressRow]) -> Vec<Entry> {
    if running || selected.is_empty() {
        return Vec::new();
    }
    let mut m = Menu::new();
    if let [row] = selected
        && row.file_action
    {
        m.item(ProgressListAction::ShowLog, "Show log")
            .sep()
            .item_if(!row.is_dir, ProgressListAction::Open, "Open")
            .item_if(!row.is_dir, ProgressListAction::OpenWith, "Open with...")
            .item(ProgressListAction::Explore, "Explore to")
            .sep();
    }
    m.item(ProgressListAction::Copy, "Copy to clipboard");
    m.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(e: &[Entry]) -> Vec<String> {
        e.iter()
            .map(|e| match e {
                Entry::Item(l) => l.title.clone(),
                Entry::Separator => "---".to_owned(),
                Entry::Sub { title, .. } => title.clone(),
            })
            .collect()
    }

    const FILE: ProgressRow = ProgressRow {
        file_action: true,
        is_dir: false,
    };

    #[test]
    fn empty_while_running_or_with_no_selection() {
        assert!(menu(true, &[FILE]).is_empty());
        assert!(menu(false, &[]).is_empty());
    }

    #[test]
    fn one_file_row() {
        assert_eq!(
            titles(&menu(false, &[FILE])),
            [
                "Show log",
                "---",
                "Open",
                "Open with...",
                "Explore to",
                "---",
                "Copy to clipboard"
            ]
        );
    }

    #[test]
    fn a_folder_has_no_open() {
        let dir = ProgressRow {
            file_action: true,
            is_dir: true,
        };
        assert_eq!(
            titles(&menu(false, &[dir])),
            ["Show log", "---", "Explore to", "---", "Copy to clipboard"]
        );
    }

    #[test]
    fn other_rows_and_several_rows_only_copy() {
        let skipped = ProgressRow {
            file_action: false,
            is_dir: false,
        };
        assert_eq!(titles(&menu(false, &[skipped])), ["Copy to clipboard"]);
        assert_eq!(titles(&menu(false, &[FILE, FILE])), ["Copy to clipboard"]);
    }
}
