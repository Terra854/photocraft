//! Engine-side Path arrangement (#13276).

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;

const ARRANGE: &str = "path.arrangeComponent";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 128, "height": 96, "background": "white"})).unwrap();
    s
}

fn square(x: i64, op: &str) -> Value {
    json!({"closed": true, "op": op, "knots": [[x, 10], [x + 14, 10], [x + 14, 24], [x, 24]]})
}

fn path() -> Value {
    json!({"subpaths": [square(10, "combine"), square(30, "subtract"), square(33, "join"), square(55, "intersect"), square(78, "exclude")]})
}

fn with_request(mut target: Value, direction: &str, subpath: usize) -> Value {
    target["direction"] = json!(direction);
    target["subpaths"] = json!([subpath]);
    target
}

fn order(path: &Value) -> Vec<i64> {
    path["subpaths"].as_array().unwrap().iter().map(|s| s["knots"][0]["anchor"][0].as_f64().unwrap() as i64).collect()
}

#[test]
fn the_four_moves_reorder_whole_components_and_return_the_selected_head() {
    for (direction, title, expected, new_head) in [
        ("front", "Bring Path Component to Front", [0, 10, 55, 78, 30, 33], 4),
        ("forward", "Bring Path Component Forward", [0, 10, 55, 30, 33, 78], 3),
        ("backward", "Send Path Component Backward", [0, 30, 33, 10, 55, 78], 1),
        ("back", "Send Path Component to Back", [30, 33, 0, 10, 55, 78], 0),
    ] {
        let mut s = session();
        // A real saved path named "layer" must not be mistaken for the active layer.
        let mut fixture = path();
        fixture["subpaths"].as_array_mut().unwrap().insert(0, square(0, "combine"));
        s.execute("path.set", json!({"name": "layer", "saved": true, "path": fixture})).unwrap();
        let target = json!({"name": "layer", "saved": true});
        let saved = |s: &Session| crate::vector_cmds::path_json(&s.active().unwrap().doc.paths.iter().find(|p| p.name == "layer").unwrap().path);
        let before = saved(&s);
        let steps = s.active().unwrap().history.past_len();

        let response = s.execute(ARRANGE, with_request(target.clone(), direction, 3)).unwrap();

        assert_eq!(order(&response["path"]), expected, "{direction}");
        assert_eq!(response["subpaths"], json!([new_head]), "{direction}: remapped selection");
        let subpaths = response["path"]["subpaths"].as_array().unwrap();
        assert_eq!((&subpaths[new_head]["op"], &subpaths[new_head + 1]["op"]), (&json!("subtract"), &json!("join")));
        assert_eq!(saved(&s), response["path"]);
        let history = &s.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some(title)));
        assert!(s.undo());
        assert_eq!(saved(&s), before);
    }
}

#[test]
fn work_shape_and_mask_reorder_through_the_registered_command() {
    for kind in ["work", "shape", "mask"] {
        let mut s = session();
        let target = match kind {
            "work" => {
                s.execute("path.set", json!({"path": path()})).unwrap();
                json!({})
            }
            "shape" => {
                let shape = s.execute("shape.create", json!({"kind": "path", "path": path()})).unwrap();
                json!({"name": "layer", "layer": shape["layer"]})
            }
            _ => {
                s.execute("layer.new.layer", json!({})).unwrap();
                let id = s.active().unwrap().active_layer.unwrap();
                s.execute("layer.vectorMask.add", json!({"layer": id.0, "path": path()})).unwrap();
                json!({"name": "layer", "layer": id.0})
            }
        };
        let original_target = s.active().unwrap().active_layer;
        let response = s.execute(ARRANGE, with_request(target.clone(), "back", 4)).unwrap();

        let inspection_target = if kind == "work" { json!({}) } else { json!({"name": "layer"}) };
        assert_eq!(order(&s.execute("path.info", inspection_target).unwrap()["path"]), [78, 10, 30, 33, 55], "{kind}");
        assert_eq!(response["subpaths"], json!([0]), "{kind}");
        assert_eq!(s.active().unwrap().active_layer, original_target, "{kind}");
    }
}

#[test]
fn a_leading_join_stays_a_separate_component_when_moved_in_front_of_another() {
    let mut s = session();
    s.execute("path.set", json!({"path": {"subpaths": [square(10, "join"), square(32, "join"), square(55, "combine")]}})).unwrap();

    let response = s.execute(ARRANGE, with_request(json!({}), "front", 0)).unwrap();

    assert_eq!(order(&response["path"]), [55, 10, 32]);
    let subpaths = response["path"]["subpaths"].as_array().unwrap();
    assert_eq!((&subpaths[1]["op"], &subpaths[2]["op"]), (&json!("combine"), &json!("join")));
}

#[test]
fn a_boundary_move_records_history_without_changing_a_live_shape() {
    let mut s = session();
    let created = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 24, 24]})).unwrap();
    let id = LayerId(created["layer"].as_u64().unwrap());
    let shape = |s: &Session| {
        let LayerContent::Shape(sh) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("expected shape") };
        (sh.path.clone(), sh.live.clone())
    };
    let before = shape(&s);
    assert!(before.1.is_some(), "test starts with a live shape");
    let steps = s.active().unwrap().history.past_len();

    let response = s.execute(ARRANGE, with_request(json!({"name": "layer", "layer": id.0}), "backward", 0)).unwrap();

    assert_eq!(response["subpaths"], json!([0]));
    assert_eq!(shape(&s), before, "the move has no effect on the live shape");
    let history = &s.active().unwrap().history;
    assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Send Path Component Backward")));
}

#[test]
fn absent_locked_and_invalid_targets_are_refused_without_editing_history() {
    let mut s = session();
    assert!(s.execute(ARRANGE, with_request(json!({}), "front", 0)).is_err(), "no Work Path");
    s.execute("path.set", json!({"path": path()})).unwrap();
    let before = s.execute("path.info", json!({})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    for params in [
        json!({"direction": "front"}),
        json!({"direction": "front", "subpaths": []}),
        json!({"direction": "front", "subpaths": [0, 3]}),
        json!({"direction": "front", "subpaths": [-1]}),
        json!({"direction": "front", "subpaths": [u64::MAX]}),
        json!({"direction": "front", "subpaths": ["0"]}),
        json!({"direction": "up", "subpaths": [0]}),
        json!({"direction": true, "subpaths": [0]}),
        json!({"direction": "front", "name": false, "subpaths": [0]}),
        json!({"direction": "front", "name": "absent", "subpaths": [0]}),
        json!({"direction": "front", "name": "layer", "layer": "unknown", "subpaths": [0]}),
        json!({"direction": "front", "typePath": true, "subpaths": [0]}),
    ] {
        assert!(s.execute(ARRANGE, params.clone()).is_err(), "{params}");
    }
    assert_eq!(s.execute("path.info", json!({})).unwrap(), before);
    assert_eq!(s.active().unwrap().history.past_len(), steps);

    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.vectorMask.add", json!({"layer": id.0, "path": path()})).unwrap();
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    let target = json!({"name": "layer", "layer": id.0});
    let before = s.execute("path.info", json!({"name": "layer"})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute(ARRANGE, with_request(target.clone(), "front", 0)).is_err());
    assert_eq!(s.execute("path.info", json!({"name": "layer"})).unwrap(), before);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}
