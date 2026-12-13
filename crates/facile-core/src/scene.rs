//! 3D in a view: `scene3d({camera lights meshes ...})`.
//!
//! A scene is plain data: a camera, lights, meshes (a geometry, a material,
//! a place) and, for the meshes that have a `body`, a mass, forces and
//! collisions. The server writes an empty `<canvas>`; the browser gives the
//! description to the 3D module (`/_facile/scene.js`, loaded only by the
//! pages that have a scene), which draws it with WebGL 2 and moves the
//! bodies. `scene3d` checks the description, so that a mistake is told where
//! it is written and not by a black canvas.

use rythme::builtins::Builtin;
use rythme::diagnostic::{Diagnostic, Fallible};
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{Record, Value};
use serde_json::{Map, Value as Json};

use crate::host;
use crate::json::to_json;
use crate::util::{self, field, name_of, tr};

/// What a scene says besides the attributes of its canvas.
const SCENE: &[&str] = &[
    "background",
    "camera",
    "controls",
    "lights",
    "meshes",
    "gravity",
    "paused",
    "report",
    "every",
    "on_frame",
    "on_pointer",
    "on_key",
    "on_collision",
];
/// The attributes of the canvas.
const CANVAS: &[&str] = &["class", "id", "style", "title", "label"];
const CAMERA: &[&str] = &["type", "position", "look_at", "up", "fov", "near", "far", "size"];
const LIGHT: &[&str] =
    &["type", "color", "intensity", "position", "target", "shadow", "sky", "ground", "distance", "angle", "penumbra", "decay"];
const MESH: &[&str] = &["id", "geometry", "material", "position", "rotation", "scale", "visible", "cast_shadow", "receive_shadow", "body"];
const GEOMETRY: &[&str] = &["type", "size", "radius", "radius_top", "radius_bottom", "height", "tube", "segments", "rings"];
const MATERIAL: &[&str] = &["type", "color", "opacity", "roughness", "metalness", "emissive", "wireframe", "flat", "side", "map"];
const BODY: &[&str] = &[
    "type",
    "mass",
    "density",
    "velocity",
    "angular_velocity",
    "force",
    "torque",
    "restitution",
    "friction",
    "rolling_friction",
    "damping",
    "angular_damping",
    "gravity_scale",
];

/// The size of a canvas that was given neither a class nor a style.
const DEFAULT_STYLE: &str = "display: block; width: 100%; height: 360px";

fn fail(span: Span, en: String, fr: String) -> Box<Diagnostic> {
    util::error("scene3d", tr(&en, &fr), span)
}

fn listed(names: &[&str], symbols: bool) -> String {
    names.iter().map(|n| if symbols { format!("`:{n}`") } else { format!("`{n}`") }).collect::<Vec<_>>().join(", ")
}

fn is_number(v: &Value) -> bool {
    match v {
        Value::Int(_) => true,
        Value::Float(x) => x.is_finite(),
        _ => false,
    }
}

/// The fields of a record are all among `known`.
fn fields(r: &Record, path: &str, known: &[&str], span: Span) -> Fallible<()> {
    for (k, _) in r.iter() {
        let k: &str = k;
        if !known.contains(&k) {
            let all = listed(known, false);
            return Err(fail(
                span,
                format!("`{path}` has no `{k}`; it takes {all}"),
                format!("`{path}` n'a pas de `{k}` ; il prend {all}"),
            ));
        }
    }
    Ok(())
}

fn record<'a>(v: &'a Value, path: &str, example: &str, span: Span) -> Fallible<&'a Record> {
    match v {
        Value::Record(r) => Ok(r),
        other => Err(fail(
            span,
            format!("`{path}` is a record, like `{example}`, not {}", util::short(other)),
            format!("`{path}` est un enregistrement, comme `{example}`, pas {}", util::short(other)),
        )),
    }
}

fn number(r: &Record, key: &str, path: &str, span: Span) -> Fallible<()> {
    match r.get(key) {
        None => Ok(()),
        Some(v) if is_number(v) => Ok(()),
        Some(other) => Err(fail(
            span,
            format!("`{path}.{key}` is a number, not {}", util::short(other)),
            format!("`{path}.{key}` est un nombre, pas {}", util::short(other)),
        )),
    }
}

fn boolean(r: &Record, key: &str, path: &str, span: Span) -> Fallible<()> {
    match r.get(key) {
        None | Some(Value::Bool(_)) => Ok(()),
        Some(other) => Err(fail(
            span,
            format!("`{path}.{key}` is `true` or `false`, not {}", util::short(other)),
            format!("`{path}.{key}` vaut `true` ou `false`, pas {}", util::short(other)),
        )),
    }
}

/// `[x y z]` (`count` numbers); with `or_one`, one number for all of them too.
fn numbers(r: &Record, key: &str, path: &str, count: usize, or_one: bool, span: Span) -> Fallible<()> {
    let example = if count == 2 { "[20 20]" } else { "[0 1.5 0]" };
    match r.get(key) {
        None => Ok(()),
        Some(Value::List(l)) if l.len() == count && l.iter().all(is_number) => Ok(()),
        Some(v) if or_one && is_number(v) => Ok(()),
        Some(other) => Err(fail(
            span,
            format!(
                "`{path}.{key}` is {count} numbers, like `{example}` (a space separates them: `[x -1 0]` is three numbers, `[x - 1 0]` two), not {}",
                util::short(other)
            ),
            format!(
                "`{path}.{key}` est {count} nombres, comme `{example}` (une espace les sépare : `[x -1 0]` fait trois nombres, `[x - 1 0]` deux), pas {}",
                util::short(other)
            ),
        )),
    }
}

/// `"#e4572e"` or `"#e52"`.
fn color(r: &Record, key: &str, path: &str, span: Span) -> Fallible<()> {
    let ok = match r.get(key) {
        None => true,
        Some(Value::Text(t)) => {
            let hex = t.strip_prefix('#').unwrap_or("");
            (hex.len() == 3 || hex.len() == 6) && hex.chars().all(|c| c.is_ascii_hexdigit())
        }
        Some(Value::Int(n)) => (0..=0xff_ffff).contains(n),
        Some(_) => false,
    };
    if ok {
        return Ok(());
    }
    let got = r.get(key).map(util::short).unwrap_or_default();
    Err(fail(
        span,
        format!("`{path}.{key}` is a color written `\"#e4572e\"` or `\"#e52\"`, not {got}"),
        format!("`{path}.{key}` est une couleur écrite `\"#e4572e\"` ou `\"#e52\"`, pas {got}"),
    ))
}

/// A choice: one of `names`, as a symbol.
fn choice(r: &Record, key: &str, path: &str, names: &[&str], span: Span) -> Fallible<()> {
    match r.get(key) {
        None => Ok(()),
        Some(v) if name_of(v).is_some_and(|n| names.contains(&n.as_str())) => Ok(()),
        Some(other) => {
            let all = listed(names, true);
            Err(fail(
                span,
                format!("`{path}.{key}` is one of {all}, not {}", util::short(other)),
                format!("`{path}.{key}` vaut {all}, pas {}", util::short(other)),
            ))
        }
    }
}

fn list<'a>(r: &'a Record, key: &str, example: &str, span: Span) -> Fallible<&'a [Value]> {
    match r.get(key) {
        None => Ok(&[]),
        Some(Value::List(l)) => Ok(l.as_slice()),
        Some(other) => Err(fail(
            span,
            format!("`{key}` is a list, like `{example}`, not {}", util::short(other)),
            format!("`{key}` est une liste, comme `{example}`, pas {}", util::short(other)),
        )),
    }
}

fn check_camera(v: &Value, span: Span) -> Fallible<()> {
    let r = record(v, "camera", "{position: [0 2 6] look_at: [0 0 0]}", span)?;
    fields(r, "camera", CAMERA, span)?;
    choice(r, "type", "camera", &["perspective", "orthographic"], span)?;
    for key in ["position", "look_at", "up"] {
        numbers(r, key, "camera", 3, false, span)?;
    }
    for key in ["fov", "near", "far", "size"] {
        number(r, key, "camera", span)?;
    }
    Ok(())
}

fn check_light(v: &Value, path: &str, span: Span) -> Fallible<()> {
    let r = record(v, path, "{type: :directional position: [3 5 2] intensity: 3}", span)?;
    fields(r, path, LIGHT, span)?;
    choice(r, "type", path, &["ambient", "hemisphere", "directional", "point", "spot"], span)?;
    for key in ["color", "sky", "ground"] {
        color(r, key, path, span)?;
    }
    for key in ["position", "target"] {
        numbers(r, key, path, 3, false, span)?;
    }
    for key in ["intensity", "distance", "angle", "penumbra", "decay"] {
        number(r, key, path, span)?;
    }
    boolean(r, "shadow", path, span)
}

fn check_body(v: &Value, path: &str, span: Span) -> Fallible<()> {
    if matches!(v, Value::Bool(_) | Value::Unit) {
        return Ok(());
    }
    let r = record(v, path, "{mass: 1 restitution: 0.6}", span)?;
    fields(r, path, BODY, span)?;
    choice(r, "type", path, &["dynamic", "static", "kinematic"], span)?;
    for key in ["velocity", "angular_velocity", "force", "torque"] {
        numbers(r, key, path, 3, false, span)?;
    }
    for key in ["mass", "density", "restitution", "friction", "rolling_friction", "damping", "angular_damping", "gravity_scale"] {
        number(r, key, path, span)?;
    }
    Ok(())
}

fn check_mesh(v: &Value, path: &str, ids: &mut Vec<String>, span: Span) -> Fallible<()> {
    let r = record(v, path, "{id: \"ball\" geometry: {type: :sphere radius: 0.5} position: [0 3 0]}", span)?;
    fields(r, path, MESH, span)?;
    if let Some(id) = r.get("id") {
        // A name is read back as a field (`event.bodies.ball`): letters, digits and `_`.
        let name = match id {
            Value::Text(t) if !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => t.to_string(),
            other => {
                return Err(fail(
                    span,
                    format!("`{path}.id` is a name made of letters, digits and `_`, like `\"ball\"`, not {}", util::short(other)),
                    format!("`{path}.id` est un nom fait de lettres, de chiffres et de `_`, comme `\"ball\"`, pas {}", util::short(other)),
                ))
            }
        };
        if ids.contains(&name) {
            return Err(fail(
                span,
                format!("two meshes are named `\"{name}\"`: give each mesh its own `id`"),
                format!("deux maillages s'appellent `\"{name}\"` : donnez à chacun son `id`"),
            ));
        }
        ids.push(name);
    }
    if let Some(g) = r.get("geometry") {
        let at = format!("{path}.geometry");
        let g = record(g, &at, "{type: :box size: [1 1 1]}", span)?;
        fields(g, &at, GEOMETRY, span)?;
        choice(g, "type", &at, &["box", "sphere", "plane", "cylinder", "cone", "torus"], span)?;
        let flat = g.get("type").and_then(name_of).as_deref() == Some("plane");
        numbers(g, "size", &at, if flat { 2 } else { 3 }, false, span)?;
        for key in ["radius", "radius_top", "radius_bottom", "height", "tube", "segments", "rings"] {
            number(g, key, &at, span)?;
        }
    }
    if let Some(m) = r.get("material") {
        let at = format!("{path}.material");
        let m = record(m, &at, "{color: \"#e4572e\" roughness: 0.4}", span)?;
        fields(m, &at, MATERIAL, span)?;
        choice(m, "type", &at, &["standard", "basic", "lambert", "normal"], span)?;
        choice(m, "side", &at, &["front", "back", "double"], span)?;
        for key in ["color", "emissive"] {
            color(m, key, &at, span)?;
        }
        for key in ["opacity", "roughness", "metalness"] {
            number(m, key, &at, span)?;
        }
        for key in ["wireframe", "flat"] {
            boolean(m, key, &at, span)?;
        }
        if let Some(other) = m.get("map").filter(|v| !matches!(v, Value::Text(_))) {
            return Err(fail(
                span,
                format!("`{at}.map` is the address of an image, like `\"/static/wood.png\"`, not {}", util::short(other)),
                format!("`{at}.map` est l'adresse d'une image, comme `\"/static/wood.png\"`, pas {}", util::short(other)),
            ));
        }
    }
    for key in ["position", "rotation"] {
        numbers(r, key, path, 3, false, span)?;
    }
    numbers(r, "scale", path, 3, true, span)?;
    for key in ["visible", "cast_shadow", "receive_shadow"] {
        boolean(r, key, path, span)?;
    }
    match r.get("body") {
        Some(b) => check_body(b, &format!("{path}.body"), span),
        None => Ok(()),
    }
}

/// `scene3d({camera lights meshes ...})`: a `<canvas>` whose scene the
/// browser draws.
fn scene3d(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let Some(Value::Record(r)) = a.first() else {
        let got = a.first().map(util::short).unwrap_or_default();
        return Err(fail(
            span,
            format!("a scene is a record: `scene3d({{camera: {{position: [0 2 6]}} meshes: [{{geometry: {{type: :box}}}}]}})`, not {got}"),
            format!("une scène est un enregistrement : `scene3d({{camera: {{position: [0 2 6]}} meshes: [{{geometry: {{type: :box}}}}]}})`, pas {got}"),
        ));
    };
    let mut attrs: Vec<(&str, Value)> = Vec::new();
    let mut scene = Record::new();
    for (k, v) in r.iter() {
        let key: &str = k;
        if SCENE.contains(&key) {
            scene.set(k.clone(), v.clone());
        } else if key == "label" {
            attrs.push(("aria-label", v.clone()));
        } else if CANVAS.contains(&key) || key.starts_with("data-") || key.starts_with("aria-") {
            attrs.push((key, v.clone()));
        } else {
            let all = listed(&[CANVAS, SCENE].concat(), false);
            return Err(fail(
                span,
                format!("a scene has no `{key}`; it takes {all}"),
                format!("une scène n'a pas de `{key}` ; elle prend {all}"),
            ));
        }
    }
    color(r, "background", "scene3d", span)?;
    if let Some(c) = r.get("camera") {
        check_camera(c, span)?;
    }
    choice(r, "controls", "scene3d", &["orbit", "none"], span)?;
    for (i, l) in list(r, "lights", "[{type: :ambient intensity: 0.4}]", span)?.iter().enumerate() {
        check_light(l, &format!("lights[{i}]"), span)?;
    }
    let mut ids = Vec::new();
    for (i, m) in list(r, "meshes", "[{geometry: {type: :box}}]", span)?.iter().enumerate() {
        check_mesh(m, &format!("meshes[{i}]"), &mut ids, span)?;
    }
    numbers(r, "gravity", "scene3d", 3, false, span)?;
    boolean(r, "paused", "scene3d", span)?;
    number(r, "every", "scene3d", span)?;
    match r.get("report") {
        None | Some(Value::Bool(_)) => {}
        Some(Value::List(l)) if l.iter().all(|x| matches!(x, Value::Text(_))) => {}
        Some(other) => {
            return Err(fail(
                span,
                format!(
                    "`report` is `true` (every body) or the names of the bodies to tell about, like `[\"ball\"]`, not {}",
                    util::short(other)
                ),
                format!(
                    "`report` vaut `true` (tous les corps) ou les noms des corps à suivre, comme `[\"ball\"]`, pas {}",
                    util::short(other)
                ),
            ))
        }
    }
    if !r.iter().any(|(k, _)| matches!(&**k, "class" | "style")) {
        attrs.push(("style", Value::text(DEFAULT_STYLE)));
    }
    if r.get("on_key").is_some() {
        // A canvas takes the keyboard once it can have the focus.
        attrs.push(("tabindex", Value::text("0")));
    }
    attrs.push(("data-scene3d", Value::text("")));
    // Written like an event: the server leaves it out of the HTML, the browser gets it.
    attrs.push(("on_scene", Value::Record(std::rc::Rc::new(scene))));
    Ok(crate::view::element("canvas", util::record(attrs), vec![]))
}

/// The scene of a `scene3d` element for the browser: its description as
/// JSON, and its handlers (`on_frame`, `on_pointer`, `on_key`,
/// `on_collision`), pushed on `handlers` and named by their position.
pub fn vdom(scene: &Record, handlers: &mut Vec<Value>) -> (Json, Map<String, Json>) {
    let mut description = Map::new();
    let mut events = Map::new();
    for (k, v) in scene.iter() {
        match k.strip_prefix("on_") {
            Some(event) => {
                events.insert(event.to_string(), Json::from(handlers.len()));
                handlers.push(v.clone());
            }
            None => {
                description.insert(k.to_string(), to_json(v));
            }
        }
    }
    (Json::Object(description), events)
}

/// What a handler of a scene gets, from what the page tells: `type` is a
/// symbol (`:down`, `:start`...), and `hit` is `Some({id point distance})`
/// or `None`.
pub fn event(it: &Interp, told: &Value) -> Value {
    let Value::Record(r) = told else { return told.clone() };
    let mut out = Record::new();
    for (k, v) in r.iter() {
        let v = match (&**k, v) {
            ("type", Value::Text(t)) => util::sym(t),
            // `null` is read as `None` already; a mesh is a record.
            ("hit", Value::Record(_)) => it.some(v.clone()),
            ("hit", _) => it.none(),
            _ => v.clone(),
        };
        out.set(k.clone(), v);
    }
    Value::Record(std::rc::Rc::new(out))
}

/// Whether a view holds a `scene3d` (the server then announces the 3D module).
pub fn is_scene(attrs: &Value) -> bool {
    field(attrs, "on_scene").is_some()
}

pub static SCENE3D: &[Builtin] = &[host!(
    "scene3d",
    "scene3d(scene)",
    1,
    1,
    scene3d,
    "3D in the view of an island: a `<canvas>` drawn with WebGL 2. `{camera: {position look_at fov} lights: [{type: :directional position intensity shadow}] meshes: [{id geometry: {type: :box size} material: {color roughness metalness} position rotation scale body: {mass restitution friction velocity force}}] background gravity controls: :orbit paused}`. Meshes with a `body` fall, collide and are pushed (`push3d`). `on_frame: F` gives `F({time dt bodies})` before each repaint (or every `every` milliseconds), with the places of the bodies named by `report`; `on_pointer`, `on_key` and `on_collision` give what happens on the canvas. `class`, `id`, `style` and `label` go to the canvas.",
    "De la 3D dans la vue d'un îlot : un `<canvas>` dessiné avec WebGL 2. `{camera: {position look_at fov} lights: [{type: :directional position intensity shadow}] meshes: [{id geometry: {type: :box size} material: {color roughness metalness} position rotation scale body: {mass restitution friction velocity force}}] background gravity controls: :orbit paused}`. Les maillages qui ont un `body` tombent, se heurtent et se poussent (`push3d`). `on_frame: F` donne `F({time dt bodies})` avant chaque image (ou toutes les `every` millisecondes), avec la place des corps nommés par `report` ; `on_pointer`, `on_key` et `on_collision` donnent ce qui se passe sur le canvas. `class`, `id`, `style` et `label` vont au canvas."
)];

pub fn define(it: &mut Interp) {
    util::define(it, SCENE3D);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{render, vdom as view_vdom};

    fn rec(fields: Vec<(&str, Value)>) -> Value {
        util::record(fields)
    }

    fn nums(n: &[f64]) -> Value {
        Value::list(n.iter().map(|x| Value::Float(*x)).collect())
    }

    fn call(v: Value) -> Fallible<Value> {
        scene3d(&mut Interp::new(), &[v], Span::default())
    }

    fn message(v: Value) -> String {
        match call(v) {
            Ok(v) => panic!("accepted: {}", render(&v)),
            Err(d) => d.render(false),
        }
    }

    fn ball() -> Value {
        rec(vec![
            ("id", Value::text("ball")),
            ("geometry", rec(vec![("type", util::sym("sphere")), ("radius", Value::Float(0.5))])),
            ("material", rec(vec![("color", Value::text("#e4572e"))])),
            ("position", nums(&[0.0, 3.0, 0.0])),
            ("body", rec(vec![("mass", Value::Int(1))])),
        ])
    }

    #[test]
    fn the_server_writes_an_empty_canvas_and_the_browser_gets_the_scene() {
        let scene = call(rec(vec![
            ("class", Value::text("stage")),
            ("label", Value::text("A ball that falls")),
            ("camera", rec(vec![("position", nums(&[0.0, 2.0, 6.0]))])),
            ("meshes", Value::list(vec![ball()])),
            ("report", Value::list(vec![Value::text("ball")])),
            ("on_frame", util::sym("tick")),
            ("on_key", util::sym("key")),
        ]))
        .unwrap();
        assert_eq!(render(&scene), "<canvas class=\"stage\" aria-label=\"A ball that falls\" tabindex=\"0\" data-scene3d=\"\"></canvas>");
        let mut handlers = Vec::new();
        let v = view_vdom(&scene, &mut handlers);
        assert_eq!(v["t"], "canvas");
        assert_eq!(v["a"]["class"], "stage");
        assert!(v["a"].get("scene").is_none() && v.get("e").is_none(), "{v}");
        assert_eq!(v["s"]["meshes"][0]["geometry"]["type"], "sphere");
        assert_eq!(v["s"]["meshes"][0]["position"][1], 3.0);
        assert_eq!(v["s"]["report"][0], "ball");
        assert!(v["s"].get("on_frame").is_none() && v["s"].get("class").is_none());
        assert_eq!(v["se"]["frame"], 0);
        assert_eq!(v["se"]["key"], 1);
        assert_eq!(handlers.len(), 2);

        // Without a class or a style, the canvas has a size.
        let plain = call(rec(vec![("meshes", Value::list(vec![]))])).unwrap();
        assert_eq!(render(&plain), format!("<canvas style=\"{DEFAULT_STYLE}\" data-scene3d=\"\"></canvas>"));
    }

    #[test]
    fn mistakes_are_told_where_they_are() {
        let with_mesh = |fields: Vec<(&str, Value)>| rec(vec![("meshes", Value::list(vec![rec(fields)]))]);
        let cases: Vec<(Value, &str)> = vec![
            (Value::text("ball"), "a scene is a record"),
            (rec(vec![("mesh", Value::list(vec![]))]), "a scene has no `mesh`"),
            (rec(vec![("camera", rec(vec![("position", nums(&[0.0, 1.0]))]))]), "`camera.position` is 3 numbers"),
            (rec(vec![("camera", rec(vec![("zoom", Value::Int(2))]))]), "`camera` has no `zoom`"),
            (rec(vec![("lights", Value::list(vec![rec(vec![("type", util::sym("sun"))])]))]), "`lights[0].type` is one of `:ambient`"),
            (rec(vec![("lights", rec(vec![]))]), "`lights` is a list"),
            (with_mesh(vec![("geometry", rec(vec![("type", util::sym("cube"))]))]), "`meshes[0].geometry.type` is one of `:box`"),
            (with_mesh(vec![("geometry", rec(vec![("type", util::sym("plane")), ("size", nums(&[1.0, 1.0, 1.0]))]))]), "is 2 numbers"),
            (with_mesh(vec![("material", rec(vec![("color", Value::text("red"))]))]), "is a color written"),
            (with_mesh(vec![("id", Value::text("my ball"))]), "letters, digits and `_`"),
            (with_mesh(vec![("body", rec(vec![("weight", Value::Int(1))]))]), "`meshes[0].body` has no `weight`"),
            (with_mesh(vec![("body", rec(vec![("type", util::sym("ghost"))]))]), "`:dynamic`, `:static`, `:kinematic`"),
            (with_mesh(vec![("scale", Value::text("big"))]), "`meshes[0].scale` is 3 numbers"),
            (rec(vec![("meshes", Value::list(vec![ball(), ball()]))]), "two meshes are named `\"ball\"`"),
            (rec(vec![("report", Value::text("ball"))]), "`report` is `true`"),
            (rec(vec![("controls", util::sym("fly"))]), "`scene3d.controls` is one of `:orbit`"),
            (rec(vec![("gravity", Value::Float(9.81))]), "`scene3d.gravity` is 3 numbers"),
        ];
        for (scene, wanted) in cases {
            let m = message(scene);
            assert!(m.contains(wanted), "{wanted:?} not in {m}");
            assert!(m.contains("scene3d"), "{m}");
        }
    }

    #[test]
    fn what_a_handler_gets() {
        let it = Interp::new();
        let hit = rec(vec![("id", Value::text("ball"))]);
        let down = event(&it, &rec(vec![("type", Value::text("down")), ("x", Value::Float(0.5)), ("hit", hit)]));
        assert_eq!(field(&down, "type").map(|t| t.repr()).as_deref(), Some(":down"));
        assert_eq!(util::variant_name(field(&down, "hit").unwrap()).as_deref(), Some("Some"));
        // What the page tells, as it is read: `"hit": null` is `None`.
        let told = crate::json::parse_json(&it, br#"{"type": "up", "x": -0.25, "hit": null}"#).unwrap();
        let up = event(&it, &told);
        assert_eq!(field(&up, "type").map(|t| t.repr()).as_deref(), Some(":up"));
        assert_eq!(util::variant_name(field(&up, "hit").unwrap()).as_deref(), Some("None"));
        let told = crate::json::parse_json(&it, br#"{"type": "down", "hit": {"id": "ball", "distance": 2.5}}"#).unwrap();
        let hit = field(&event(&it, &told), "hit").cloned().unwrap();
        assert_eq!(util::variant_name(&hit).as_deref(), Some("Some"));
        assert_eq!(field(&util::payload(&hit), "id").map(|i| i.display()).as_deref(), Some("ball"));
        let frame = event(&it, &rec(vec![("time", Value::Float(1.5)), ("bodies", rec(vec![]))]));
        assert!(matches!(field(&frame, "time"), Some(Value::Float(_))));
    }
}
