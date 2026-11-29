use serde_json::json;

use super::*;

fn falling() -> Json {
    json!({
        "camera": { "position": [0, 2, 8], "look_at": [0, 1, 0] },
        "lights": [{ "type": "ambient", "intensity": 0.5 }, { "type": "directional", "position": [3, 5, 2], "intensity": 3, "shadow": true }],
        "meshes": [
            { "id": "floor", "geometry": { "type": "plane", "size": [20, 20] }, "rotation": [-std::f64::consts::FRAC_PI_2, 0, 0], "body": true },
            { "id": "ball", "geometry": { "type": "sphere", "radius": 0.5 }, "position": [0, 3, 0], "body": { "mass": 2, "restitution": 0.1 } },
            { "id": "sign", "geometry": { "type": "box", "size": [1, 1, 1] }, "position": [4, 3, 0] },
        ],
        "report": ["ball"],
    })
}

fn run(world: &mut World, seconds: f32) {
    for _ in 0..(seconds * 60.0) as usize {
        world.step(1.0 / 60.0);
    }
}

#[test]
fn a_body_falls_lands_and_a_mesh_without_body_stays() {
    let mut world = World::new();
    world.apply(&falling());
    assert_eq!(world.touched(), 5, "the camera, the lights and three meshes");
    assert_eq!(world.physics().len(), 2);
    assert_eq!(world.body("floor").unwrap().kind, BodyKind::Static);
    assert_eq!(world.body("ball").unwrap().kind, BodyKind::Dynamic);
    assert!((world.body("ball").unwrap().mass() - 2.0).abs() < 1e-5);
    assert!(world.body("sign").is_none());

    run(&mut world, 0.25);
    let y = world.position("ball").unwrap().y;
    // Free fall: 3 - g t² / 2.
    assert!((y - (3.0 - 0.5 * 9.81 * 0.25 * 0.25)).abs() < 0.02, "{y}");
    run(&mut world, 3.0);
    let y = world.position("ball").unwrap().y;
    assert!((y - 0.5).abs() < 0.02, "it rests on the floor: {y}");
    assert_eq!(world.position("sign").unwrap().y, 3.0);
    assert!((world.time() - 3.25).abs() < 1e-3);

    // What the island is told: the bodies asked for, and the pairs that touched.
    let report = world.report();
    assert_eq!(report.as_object().unwrap().len(), 1);
    let at = &report["ball"]["position"];
    assert!((at[1].as_f64().unwrap() - 0.5).abs() < 0.02, "{report}");
    assert!(report["ball"]["velocity"].is_array() && report["ball"]["sleeping"].is_boolean());
    let hits = world.take_collisions();
    assert!(
        hits.iter()
            .any(|h| h["type"] == "start" && [&h["a"], &h["b"]].contains(&&json!("ball")) && [&h["a"], &h["b"]].contains(&&json!("floor"))),
        "{hits:?}"
    );
    assert!(world.take_collisions().is_empty());
}

#[test]
fn the_same_description_touches_nothing_and_a_change_touches_one_mesh() {
    let mut world = World::new();
    let first = falling();
    world.apply(&first);
    run(&mut world, 0.5);
    let fallen = world.position("ball").unwrap();
    assert!(fallen.y < 2.5);

    // The view gives the same description at each message: the body keeps falling from where it is.
    world.apply(&first);
    assert_eq!(world.touched(), 0);
    assert_eq!(world.position("ball").unwrap(), fallen);

    // Another color: the mesh is touched, its body is not moved.
    let mut painted = first.clone();
    painted["meshes"][1]["material"] = json!({ "color": "#e4572e" });
    world.apply(&painted);
    assert_eq!(world.touched(), 1);
    assert_eq!(world.position("ball").unwrap(), fallen);
    let velocity = world.body("ball").unwrap().linear_velocity;
    assert!(velocity.y < -1.0, "still falling: {velocity:?}");

    // A place the description changes is given to the body.
    let mut lifted = painted.clone();
    lifted["meshes"][1]["position"] = json!([1, 6, 0]);
    world.apply(&lifted);
    assert_eq!(world.touched(), 1);
    assert_eq!(world.position("ball").unwrap(), Vector3::new(1.0, 6.0, 0.0));
    assert_eq!(world.body("ball").unwrap().position, Vector3::new(1.0, 6.0, 0.0));

    // A mesh that leaves the description leaves the scene and the physics.
    let mut without = lifted.clone();
    without["meshes"].as_array_mut().unwrap().remove(1);
    world.apply(&without);
    assert_eq!(world.touched(), 1);
    assert!(world.position("ball").is_none());
    assert_eq!(world.physics().len(), 1);
    assert_eq!(world.scene().len(), 4, "two lights and two meshes");
}

#[test]
fn forces_pushes_gravity_and_pause() {
    let mut world = World::new();
    let mut d = json!({
        "gravity": [0, 0, 0],
        "meshes": [
            { "id": "a", "geometry": { "type": "box", "size": [1, 1, 1] }, "body": { "mass": 1, "force": [2, 0, 0] } },
            { "id": "b", "geometry": { "type": "box", "size": [1, 1, 1] }, "position": [0, 5, 0], "body": { "mass": 4 } },
            { "id": "c", "geometry": { "type": "sphere" }, "position": [0, -5, 0], "body": { "velocity": [0, 0, 3] } },
        ],
        "report": true,
    });
    world.apply(&d);
    run(&mut world, 1.0);
    // a = F / m = 2 m/s²: one meter after a second.
    let a = world.position("a").unwrap();
    assert!((a.x - 1.0).abs() < 0.05 && a.y.abs() < 1e-3, "{a:?}");
    // Without gravity and without a force, a body stays; with a velocity, it goes straight.
    assert!(world.position("b").unwrap().distance(Vector3::new(0.0, 5.0, 0.0)) < 1e-3);
    assert!((world.position("c").unwrap().z - 3.0).abs() < 0.05);
    assert_eq!(world.report().as_object().unwrap().len(), 3);

    // A push of 8 N·s on 4 kg: 2 m/s.
    assert!(world.push("b", Vector3::new(8.0, 0.0, 0.0)));
    assert!(!world.push("nobody", Vector3::X));
    run(&mut world, 1.0);
    assert!((world.position("b").unwrap().x - 2.0).abs() < 0.05);

    // Paused: nothing moves, and the time stops.
    d["paused"] = json!(true);
    world.apply(&d);
    let (at, time) = (world.position("b").unwrap(), world.time());
    run(&mut world, 1.0);
    assert_eq!(world.position("b").unwrap(), at);
    assert_eq!(world.time(), time);

    // Gravity comes back, the force of `a` goes: `b` falls.
    d["paused"] = json!(false);
    d["gravity"] = json!([0, -10, 0]);
    d["meshes"][0]["body"] = json!({ "mass": 1 });
    world.apply(&d);
    run(&mut world, 0.5);
    assert!(world.position("b").unwrap().y < 4.0);

    // Without its body, a mesh is where the description says.
    d["meshes"][1]["body"] = Json::Null;
    world.apply(&d);
    assert_eq!(world.position("b").unwrap(), Vector3::new(0.0, 5.0, 0.0));
    assert_eq!(world.physics().len(), 2);
}

#[test]
fn bodies_collide_and_a_kinematic_one_pushes() {
    let mut world = World::new();
    let mut d = json!({
        "gravity": [0, 0, 0],
        "meshes": [
            { "id": "bat", "geometry": { "type": "box", "size": [0.4, 2, 2] }, "position": [-3, 0, 0], "body": { "type": "kinematic" } },
            { "id": "ball", "geometry": { "type": "sphere", "radius": 0.5 }, "body": { "mass": 1 } },
            { "id": "wall", "geometry": { "type": "box", "size": [0.4, 4, 4] }, "position": [6, 0, 0], "body": { "type": "static" } },
        ],
    });
    world.apply(&d);
    // The description moves the bat towards the ball, a little at each frame.
    for i in 1..=60 {
        d["meshes"][0]["position"] = json!([-3.0 + 3.0 * f64::from(i) / 60.0, 0, 0]);
        world.apply(&d);
        world.step(1.0 / 60.0);
    }
    assert_eq!(world.position("bat").unwrap(), Vector3::new(0.0, 0.0, 0.0));
    let ball = world.position("ball").unwrap();
    assert!(ball.x > 0.6, "pushed away: {ball:?}");
    run(&mut world, 4.0);
    let ball = world.position("ball").unwrap();
    assert!(ball.x < 5.4 && ball.x > 0.6, "stopped by the wall, not through it: {ball:?}");
    assert_eq!(world.position("wall").unwrap(), Vector3::new(6.0, 0.0, 0.0));
    let hits = world.take_collisions();
    assert!(hits.iter().any(|h| h["type"] == "start" && (h["a"] == "wall" || h["b"] == "wall")), "{hits:?}");
}

#[test]
fn the_pointer_finds_the_nearest_mesh() {
    let mut world = World::new();
    world.apply(&json!({
        "camera": { "position": [0, 0, 10], "look_at": [0, 0, 0], "fov": 60 },
        "meshes": [
            { "id": "far", "geometry": { "type": "box", "size": [6, 6, 2] }, "position": [0, 0, -4] },
            { "id": "near", "geometry": { "type": "sphere", "radius": 1 } },
            { "id": "hidden", "geometry": { "type": "sphere", "radius": 1 }, "position": [0, 0, 5], "visible": false },
        ],
    }));
    let hit = world.pick(0.0, 0.0, 1.5).unwrap();
    assert_eq!(hit["id"], "near");
    assert!((hit["distance"].as_f64().unwrap() - 8.9).abs() < 0.01, "{hit}");
    assert!((hit["point"][2].as_f64().unwrap() - 1.0).abs() < 0.01, "{hit}");
    // Beside the ball (its radius is seen under about 0.17 of the half height), the box behind it.
    let hit = world.pick(0.0, 0.2, 1.5).unwrap();
    assert_eq!(hit["id"], "far", "{hit}");
    assert!(world.pick(0.9, 0.9, 1.5).is_none());
}

#[test]
fn cameras_lights_and_colors() {
    let mut world = World::new();
    world.apply(&json!({
        "background": "#102030",
        "camera": { "type": "orthographic", "size": 4, "position": [0, 0, 5] },
        "controls": "orbit",
        "lights": [
            { "type": "hemisphere", "sky": "#fff", "ground": "#222" },
            { "type": "point", "position": [0, 2, 0], "intensity": 40, "distance": 9 },
            { "type": "spot", "position": [0, 4, 0], "target": [1, 0, 0], "angle": 0.4, "shadow": true },
        ],
        "meshes": [{ "geometry": { "type": "torus" }, "material": { "type": "basic", "color": "#f00", "opacity": 0.5, "side": "double" } }],
    }));
    assert!(world.orbit());
    assert_eq!(world.scene().background, Some(Color::hex(0x102030)));
    world.fit(2.0);
    match world.eye() {
        Eye::Orthographic(c) => assert_eq!((c.left, c.right, c.top, c.bottom), (-4.0, 4.0, 2.0, -2.0)),
        other => panic!("{other:?}"),
    }
    let frame = world.scene().frame(world.eye(), 2.0);
    assert_eq!(frame.meshes.len(), 1);
    assert_eq!((frame.lights.point.len(), frame.lights.spot.len()), (1, 1));
    assert_eq!(frame.lights.point[0].distance, 9.0);
    assert!(frame.lights.hemisphere.is_some());
    assert_eq!(frame.lights.shadows.len(), 1);
    let surface = frame.meshes[0].material.surface();
    assert_eq!(surface.color, Color::hex(0xff0000));
    assert!(surface.transparent && surface.side == Side::Double);
    // A mesh without a name is known by its place.
    assert!(world.position("#0").is_some());

    // Without `lights`, a soft light and a sun; with an empty list, the dark.
    let mut lit = World::new();
    lit.apply(&json!({ "meshes": [{ "geometry": { "type": "box" } }] }));
    let frame = lit.scene().frame(lit.eye(), 1.0);
    assert_eq!(frame.lights.directional.len(), 1);
    assert!(frame.lights.ambient.r > 0.1, "{:?}", frame.lights.ambient);
    lit.apply(&json!({ "lights": [], "meshes": [{ "geometry": { "type": "box" } }] }));
    let frame = lit.scene().frame(lit.eye(), 1.0);
    assert_eq!((frame.lights.directional.len(), frame.lights.ambient), (0, Color::BLACK));

    assert_eq!(color(Some(&json!("#e52")), Color::BLACK), Color::hex(0xee5522));
    assert_eq!(color(Some(&json!(0x44aa88)), Color::BLACK), Color::hex(0x44aa88));
    assert_eq!(color(Some(&json!("tomato")), Color::WHITE), Color::WHITE);
}
