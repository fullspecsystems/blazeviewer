//! The tree for screen readers, on its way out.
//!
//! AccessKit (0.24 of its consumer, which goes with our egui) can't take an element that has moved to another parent: when the old parent goes in the same update, it takes
//! the element along, and the library then ends the program (Dowd, 2026-12-31: Settings, Shortcuts). That needs no screen reader, only a program that listens. Our own
//! rows give their controls numbers of their own ([`card_row`](crate::card_row)). This is for everything else.

use egui::accesskit::{NodeBuilder, NodeId, Role, Tree, TreeUpdate};
use std::collections::HashMap;

/// A tree with only the window.
pub fn only_the_window() -> TreeUpdate {
    let root = NodeId(egui::accesskit_root_id().value());
    TreeUpdate {
        nodes: vec![(root, NodeBuilder::new(Role::Window).build())],
        tree: Some(Tree::new(root)),
        focus: root,
    }
}

/// Which element was in which at the last update.
#[derive(Default)]
pub struct Parents(HashMap<NodeId, NodeId>);

impl Parents {
    /// Whether something in `update` has another parent than before. Then the system gets [`only_the_window`] first. egui sends the whole tree each time, so nothing
    /// is lost by that.
    pub fn moved(&mut self, update: &TreeUpdate) -> bool {
        let now: HashMap<NodeId, NodeId> = update
            .nodes
            .iter()
            .flat_map(|(id, node)| node.children().iter().map(|child| (*child, *id)))
            .collect();
        let moved = now
            .iter()
            .any(|(child, parent)| self.0.get(child).is_some_and(|before| before != parent));
        self.0 = now;
        moved
    }

    /// The system has [`only_the_window`].
    pub fn forget(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) struct Nobody;
    impl accesskit_consumer::TreeChangeHandler for Nobody {
        fn node_added(&mut self, _: &accesskit_consumer::Node) {}
        fn node_updated(&mut self, _: &accesskit_consumer::Node, _: &accesskit_consumer::Node) {}
        fn focus_moved(
            &mut self,
            _: Option<&accesskit_consumer::Node>,
            _: Option<&accesskit_consumer::Node>,
        ) {
        }
        fn node_removed(&mut self, _: &accesskit_consumer::Node) {}
    }

    /// One button that keeps its number and goes from group to group.
    fn frame(ctx: &egui::Context, group: u32) -> TreeUpdate {
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let id = egui::Id::new(("group", group));
                ctx.accesskit_node_builder(id, |b| b.set_role(Role::Group));
                ctx.with_accessibility_parent(id, || {
                    let place = egui::Rect::from_min_size(
                        egui::pos2(10.0, 10.0 * group as f32),
                        egui::vec2(20.0, 8.0),
                    );
                    let r = ui.interact(place, egui::Id::new("wanders"), egui::Sense::click());
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Wanders")
                    });
                });
            });
        });
        out.platform_output.accesskit_update.expect("a tree")
    }

    #[test]
    fn an_element_may_move_to_another_group() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut parents = Parents::default();
        let first = frame(&ctx, 1);
        assert!(!parents.moved(&first), "nothing was there before");
        let mut tree = accesskit_consumer::Tree::new(first, true);
        let mut fresh = 0;
        for group in [1, 2, 2, 3, 1] {
            let update = frame(&ctx, group);
            if parents.moved(&update) {
                fresh += 1;
                tree.update_and_process_changes(only_the_window(), &mut Nobody);
            }
            tree.update_and_process_changes(update, &mut Nobody);
            let said: Vec<_> = tree.state().serialize().nodes;
            assert!(
                said.iter().any(|(_, n)| n.name() == Some("Wanders")),
                "it's there in group {group}"
            );
        }
        assert_eq!(fresh, 3, "only when it moved");
        parents.forget();
        assert!(!parents.moved(&frame(&ctx, 2)));
    }

    /// If this fails, the library can do it by itself, and [`Parents`] can go.
    #[test]
    #[should_panic(expected = "None")]
    fn the_library_still_cant_do_it() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut tree = accesskit_consumer::Tree::new(frame(&ctx, 1), true);
        for group in [2, 3, 1] {
            tree.update_and_process_changes(frame(&ctx, group), &mut Nobody);
        }
    }
}
