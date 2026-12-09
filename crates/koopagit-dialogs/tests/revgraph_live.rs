//! The Revision Graph's background load and in-place selection, on a real
//! repository and a running event loop (one test per binary: the testing
//! backend's event loop can be set up once per process).

mod common;

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_dialogs::{GraphNode, RevisionGraphDialog, revgraph};
use slint::{ComponentHandle, Model, VecModel};

fn commit(git: &Git, file: &str, msg: &str) {
    std::fs::write(git.workdir().join(file), msg).unwrap();
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", msg]).unwrap();
}

/// The address of the `VecModel` behind the dialog's `nodes` property.
fn model_addr(d: &RevisionGraphDialog) -> usize {
    let nodes = d.get_nodes();
    nodes
        .as_any()
        .downcast_ref::<VecModel<GraphNode>>()
        .unwrap() as *const _ as usize
}

#[test]
fn revision_graph_loads_in_the_background() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    commit(&git, "a.txt", "one");
    git.run(["tag", "v1"]).unwrap();
    commit(&git, "a.txt", "two");
    git.run(["branch", "side", "HEAD~1"]).unwrap();
    // A tall graph: every commit has a tag, so each one is a node.
    for i in 0..60 {
        commit(&git, "a.txt", &format!("c{i}"));
        git.run(["tag", &format!("t{i}")]).unwrap();
    }
    const TOTAL: usize = 61;

    let dlg = revgraph::open_for_test(dir.path().to_owned()).unwrap();
    // Right after opening, nothing is loaded yet.
    assert!(dlg.get_loading());
    assert_eq!(dlg.get_status_text(), "Loading...");
    assert_eq!(dlg.get_nodes().row_count(), 0);
    dlg.show().unwrap();

    let weak = dlg.as_weak();
    assert!(
        spin_until({
            let weak = weak.clone();
            move || {
                weak.upgrade()
                    .is_some_and(|d| d.get_nodes().row_count() > 0)
            }
        }),
        "the graph loads"
    );
    assert!(!dlg.get_loading());
    assert_eq!(dlg.get_status_text(), format!("{TOTAL} node(s)"));
    // Only the nodes near the viewport exist as elements.
    let n = dlg.get_nodes().row_count();
    assert!(n > 0 && n < TOTAL, "{n} of {TOTAL} nodes shown");
    let first_index = |d: &RevisionGraphDialog| d.get_nodes().row_data(0).unwrap().index;
    assert_eq!(first_index(&dlg), 0);

    // A click keeps the model and changes only the clicked row.
    let model = model_addr(&dlg);
    dlg.invoke_node_clicked(1, false);
    assert_eq!(model_addr(&dlg), model, "the same model after a click");
    assert_eq!(dlg.get_nodes().row_count(), n);
    assert!(dlg.get_nodes().row_data(1).unwrap().selected);
    assert!(!dlg.get_nodes().row_data(0).unwrap().selected);
    assert_eq!(
        dlg.get_status_text(),
        format!("{TOTAL} node(s), 1 selected")
    );
    assert!(dlg.get_one_selected());

    // Scrolling down moves the shown range; the model still holds fewer nodes than the graph.
    let w = dlg.window();
    for _ in 0..40 {
        press(w, K::PageDown);
    }
    assert!(
        spin_until({
            let weak = weak.clone();
            move || weak.upgrade().is_some_and(|d| first_index(&d) > 0)
        }),
        "scrolling shows later nodes"
    );
    assert!(dlg.get_nodes().row_count() < TOTAL);
    assert_eq!(model_addr(&dlg), model);
    // The selected node left the range, and the selection did not change.
    assert_eq!(
        dlg.get_status_text(),
        format!("{TOTAL} node(s), 1 selected")
    );

    // A toggle shows its new check mark at once and loads again.
    assert!(dlg.get_all_tags());
    dlg.invoke_toggle_all_tags();
    assert!(!dlg.get_all_tags());
    assert!(dlg.get_loading());
    assert_eq!(dlg.get_status_text(), "Loading...");
    assert_eq!(dlg.get_nodes().row_count(), 0);
    assert!(!dlg.get_one_selected());
    assert!(
        spin_until({
            let weak = weak.clone();
            move || {
                weak.upgrade()
                    .is_some_and(|d| !d.get_loading() && d.get_nodes().row_count() > 0)
            }
        }),
        "the graph loads again"
    );
    assert_eq!(model_addr(&dlg), model, "one model for the dialog's life");
    assert!(!dlg.get_all_tags());
}
