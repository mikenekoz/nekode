use super::*;

fn node(id: u64, rect: Rect, layer: u8, z: u32, sense: Sense) -> Node {
    Node {
        id: Id(id),
        rect,
        layer,
        z,
        sense,
        kind: NodeKind::Unknown,
    }
}

#[test]
fn hit_test_prefers_higher_layer() {
    let mut tree = UiTree::new();
    let r = Rect::new(0, 0, 10, 10);
    tree.push(node(1, r, 0, 1, Sense::CLICK));
    tree.push(node(2, r, 1, 0, Sense::CLICK));

    let hit = tree
        .hit_test_with_sense(Pos::new(5, 5), Sense::CLICK)
        .unwrap();
    assert_eq!(hit.id, Id(2));
}

#[test]
fn hit_test_prefers_higher_z_within_same_layer() {
    let mut tree = UiTree::new();
    let r = Rect::new(0, 0, 10, 10);
    tree.push(node(1, r, 0, 1, Sense::CLICK));
    tree.push(node(2, r, 0, 2, Sense::CLICK));

    let hit = tree
        .hit_test_with_sense(Pos::new(5, 5), Sense::CLICK)
        .unwrap();
    assert_eq!(hit.id, Id(2));
}

#[test]
fn hit_test_with_sense_filters_nodes() {
    let mut tree = UiTree::new();
    let r = Rect::new(0, 0, 10, 10);
    tree.push(node(1, r, 0, 1, Sense::CLICK));
    tree.push(node(2, r, 0, 2, Sense::HOVER));

    assert_eq!(
        tree.hit_test_with_sense(Pos::new(5, 5), Sense::CLICK)
            .unwrap()
            .id,
        Id(1)
    );
    assert_eq!(
        tree.hit_test_with_sense(Pos::new(5, 5), Sense::HOVER)
            .unwrap()
            .id,
        Id(2)
    );
    assert!(tree
        .hit_test_with_sense(Pos::new(5, 5), Sense::CONTEXT_MENU)
        .is_none());
}
