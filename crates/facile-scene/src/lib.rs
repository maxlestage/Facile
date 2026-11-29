//! 3D for the islands of Facile.
//!
//! A component's `view` holds a `scene3d({camera lights meshes ...})`: plain
//! Rythme data. The page gives that description, as JSON, to a [`World`],
//! which keeps a scene of Active (`active::scene`) in step with it: only what
//! changed between two descriptions is touched. Meshes with a `body` are
//! bodies of Active's physics (`active::physics`): gravity, forces and
//! collisions move them at each [`World::step`], and [`World::report`] tells
//! where they are.
//!
//! Everything here runs without a browser (and is tested so). The browser
//! side (`web`, compiled for `wasm32` only) draws the scene with Active's
//! WebGL 2 renderer.

use std::collections::HashMap;

use active::physics::{Body, BodyId, BodyKind, Collider, CollisionEvent, PhysicsWorld, Shape};
use active::scene::math::Matrix4;
use active::scene::{
    AmbientLight, BoxGeometry, BufferGeometry, Camera, Color, ConeGeometry, CylinderGeometry, DirectionalLight, Euler, Geometry,
    HemisphereLight, Material, Mesh, MeshBasicMaterial, MeshLambertMaterial, MeshNormalMaterial, MeshStandardMaterial, ObjectId,
    OrthographicCamera, PerspectiveCamera, PlaneGeometry, PointLight, Quaternion, Scene, Side, SphereGeometry, SpotLight, Texture,
    TorusGeometry, Vector3,
};
use serde_json::{json, Map, Value as Json};

#[cfg(target_arch = "wasm32")]
mod web;

/// The longest time simulated at once: a slow frame slows the scene down
/// instead of letting bodies go through each other.
const MAX_STEP: f32 = 1.0 / 30.0;

/// The camera of a scene.
#[derive(Clone, Debug, PartialEq)]
pub enum Eye {
    Perspective(PerspectiveCamera),
    Orthographic(OrthographicCamera),
}

impl Camera for Eye {
    fn world_matrix(&self) -> Matrix4 {
        match self {
            Eye::Perspective(c) => c.world_matrix(),
            Eye::Orthographic(c) => c.world_matrix(),
        }
    }

    fn projection(&self, aspect: f32) -> Matrix4 {
        match self {
            Eye::Perspective(c) => c.projection(aspect),
            Eye::Orthographic(c) => c.projection(aspect),
        }
    }
}

/// One mesh of the description.
struct Entry {
    object: ObjectId,
    /// Its last description: what differs in the next one is what changed.
    spec: Json,
    body: Option<BodyId>,
    /// The force and the torque of its description, applied at each step.
    force: Vector3,
    torque: Vector3,
    /// Where a kinematic body must be at the end of the next step.
    target: Option<(Vector3, Quaternion)>,
}

/// Which bodies [`World::report`] tells about.
#[derive(Clone, Debug, PartialEq)]
enum Report {
    Nothing,
    All,
    These(Vec<String>),
}

/// A scene and its physics, kept in step with a description.
pub struct World {
    scene: Scene,
    eye: Eye,
    eye_spec: Json,
    physics: PhysicsWorld,
    entries: HashMap<String, Entry>,
    /// The ids, in the order of the description.
    order: Vec<String>,
    lights: Vec<ObjectId>,
    lights_spec: Json,
    geometries: HashMap<String, Geometry>,
    textures: HashMap<String, Texture>,
    report: Report,
    paused: bool,
    orbit: bool,
    /// The target of the orbit controls: what the camera looks at.
    look_at: Vector3,
    /// Seconds simulated since the scene began.
    time: f64,
    collisions: Vec<Json>,
    /// How many objects were made, changed or removed by the last description.
    touched: usize,
}

impl Default for World {
    fn default() -> World {
        World::new()
    }
}

fn number(j: &Json) -> Option<f32> {
    j.as_f64().map(|n| n as f32).filter(|n| n.is_finite())
}

fn num(spec: &Json, key: &str, default: f32) -> f32 {
    spec.get(key).and_then(number).unwrap_or(default)
}

fn flag(spec: &Json, key: &str, default: bool) -> bool {
    spec.get(key).and_then(Json::as_bool).unwrap_or(default)
}

fn word<'a>(spec: &'a Json, key: &str, default: &'a str) -> &'a str {
    spec.get(key).and_then(Json::as_str).unwrap_or(default)
}

/// `[x y z]`, or one number for the three.
fn vector(j: Option<&Json>, default: Vector3) -> Vector3 {
    match j {
        Some(Json::Array(a)) if a.len() == 3 => match (number(&a[0]), number(&a[1]), number(&a[2])) {
            (Some(x), Some(y), Some(z)) => Vector3::new(x, y, z),
            _ => default,
        },
        Some(n) => number(n).map(Vector3::splat).unwrap_or(default),
        None => default,
    }
}

fn pair(j: Option<&Json>, default: (f32, f32)) -> (f32, f32) {
    match j {
        Some(Json::Array(a)) if a.len() >= 2 => (number(&a[0]).unwrap_or(default.0), number(&a[1]).unwrap_or(default.1)),
        Some(n) => number(n).map(|n| (n, n)).unwrap_or(default),
        None => default,
    }
}

/// `"#e4572e"`, `"#e52"`, or a number (`0xe4572e`).
pub fn color(j: Option<&Json>, default: Color) -> Color {
    match j {
        Some(Json::String(s)) => {
            let hex = s.trim_start_matches('#');
            let wide: String = if hex.len() == 3 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.to_string() };
            match (wide.len(), u32::from_str_radix(&wide, 16)) {
                (6, Ok(n)) => Color::hex(n),
                _ => default,
            }
        }
        Some(n) => n.as_u64().map(|n| Color::hex(n as u32)).unwrap_or(default),
        None => default,
    }
}

fn array(v: Vector3) -> Json {
    // Six digits are enough for a place, and keep the messages short.
    let round = |n: f32| (f64::from(n) * 1e5).round() / 1e5;
    json!([round(v.x), round(v.y), round(v.z)])
}

/// The `XYZ` Euler angles of a rotation.
fn euler(q: Quaternion) -> Euler {
    let m = Matrix4::compose(Vector3::ZERO, q, Vector3::ONE);
    let e = &m.elements;
    let (m11, m12, m13) = (e[0], e[4], e[8]);
    let (m22, m23) = (e[5], e[9]);
    let (m32, m33) = (e[6], e[10]);
    let y = m13.clamp(-1.0, 1.0).asin();
    let (x, z) = if m13.abs() < 0.999_999_9 { ((-m23).atan2(m33), (-m12).atan2(m11)) } else { (m32.atan2(m22), 0.0) };
    Euler::new(x, y, z)
}

/// How fast to turn from `from` to `to` in `dt` seconds.
fn turn_rate(from: Quaternion, to: Quaternion, dt: f32) -> Vector3 {
    let mut d = to * from.inverse();
    if d.w < 0.0 {
        d = Quaternion::from_xyzw(-d.x, -d.y, -d.z, -d.w);
    }
    let axis = Vector3::new(d.x, d.y, d.z);
    let s = axis.length();
    if s < 1e-7 {
        return Vector3::ZERO;
    }
    axis / s * (2.0 * s.atan2(d.w) / dt.max(1e-6))
}

/// The geometry of a description: `{type: "sphere", radius: 0.5}`.
fn geometry(spec: &Json) -> Geometry {
    let segments = |key: &str, default: u32| spec.get(key).and_then(Json::as_u64).map(|n| (n as u32).clamp(3, 256)).unwrap_or(default);
    match word(spec, "type", "box") {
        "sphere" => SphereGeometry::new(num(spec, "radius", 0.5), segments("segments", 32), segments("rings", 16)),
        "plane" => {
            let (w, h) = pair(spec.get("size"), (1.0, 1.0));
            PlaneGeometry::new(w, h)
        }
        "cylinder" => {
            let r = num(spec, "radius", 0.5);
            CylinderGeometry::new(
                num(spec, "radius_top", r),
                num(spec, "radius_bottom", r),
                num(spec, "height", 1.0),
                segments("segments", 32),
            )
        }
        "cone" => ConeGeometry::new(num(spec, "radius", 0.5), num(spec, "height", 1.0), segments("segments", 32)),
        "torus" => TorusGeometry::new(num(spec, "radius", 0.5), num(spec, "tube", 0.2), segments("segments", 16), segments("rings", 48)),
        _ => {
            let s = vector(spec.get("size"), Vector3::ONE);
            BoxGeometry::new(s.x, s.y, s.z)
        }
    }
}

/// How a geometry collides: its exact shape, or its bounding box.
fn collider(geometry: &BufferGeometry) -> Collider {
    if let Some(c) = geometry.collider() {
        return *c;
    }
    let (min, max) = geometry.bounding_box();
    let half = (max - min) * 0.5;
    Collider::new(Shape::Cuboid { half_extents: half.max(Vector3::splat(0.005)) }).with_offset((min + max) * 0.5)
}

fn body_kind(spec: &Json, flat: bool) -> BodyKind {
    match word(spec, "type", if flat { "static" } else { "dynamic" }) {
        "static" => BodyKind::Static,
        "kinematic" => BodyKind::Kinematic,
        _ => BodyKind::Dynamic,
    }
}

impl World {
    /// An empty scene, seen from `[0 0 5]`, with Earth's gravity.
    pub fn new() -> World {
        let mut camera = PerspectiveCamera::new(50.0, 0.0, 0.1, 1000.0);
        camera.position = Vector3::new(0.0, 0.0, 5.0);
        World {
            scene: Scene::new(),
            eye: Eye::Perspective(camera),
            eye_spec: Json::Null,
            physics: PhysicsWorld::new(),
            entries: HashMap::new(),
            order: Vec::new(),
            lights: Vec::new(),
            lights_spec: Json::Null,
            geometries: HashMap::new(),
            textures: HashMap::new(),
            report: Report::Nothing,
            paused: false,
            orbit: false,
            look_at: Vector3::ZERO,
            time: 0.0,
            collisions: Vec::new(),
            touched: 0,
        }
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn eye(&self) -> &Eye {
        &self.eye
    }

    pub fn eye_mut(&mut self) -> &mut Eye {
        &mut self.eye
    }

    /// Whether the description asks for orbit controls (`controls: :orbit`).
    pub fn orbit(&self) -> bool {
        self.orbit
    }

    /// What the camera looks at.
    pub fn look_at(&self) -> Vector3 {
        self.look_at
    }

    pub fn physics(&self) -> &PhysicsWorld {
        &self.physics
    }

    /// Seconds simulated since the scene began.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// How many objects the last description made, changed or removed.
    pub fn touched(&self) -> usize {
        self.touched
    }

    /// Where a mesh is.
    pub fn position(&self, id: &str) -> Option<Vector3> {
        self.entries.get(id).map(|e| self.scene[e.object].position)
    }

    /// The body of a mesh.
    pub fn body(&self, id: &str) -> Option<&Body> {
        self.physics.body(self.entries.get(id)?.body?)
    }

    /// Brings the scene to a new description, touching only what changed.
    pub fn apply(&mut self, description: &Json) {
        self.touched = 0;
        self.scene.background = description.get("background").filter(|b| !b.is_null()).map(|b| color(Some(b), Color::BLACK));
        self.physics.gravity = vector(description.get("gravity"), Vector3::new(0.0, -9.81, 0.0));
        self.paused = flag(description, "paused", false);
        self.orbit = matches!(description.get("controls"), Some(Json::String(s)) if s == "orbit");
        self.report = match description.get("report") {
            Some(Json::Bool(true)) => Report::All,
            Some(Json::Array(ids)) => Report::These(ids.iter().filter_map(|i| i.as_str().map(String::from)).collect()),
            _ => Report::Nothing,
        };
        self.apply_camera(description.get("camera").unwrap_or(&Json::Null));
        self.apply_lights(description.get("lights").filter(|l| !l.is_null()).unwrap_or(&Json::Bool(false)));
        self.apply_meshes(description.get("meshes").and_then(Json::as_array).map(Vec::as_slice).unwrap_or(&[]));
    }

    fn apply_camera(&mut self, spec: &Json) {
        if *spec == self.eye_spec {
            return;
        }
        self.eye_spec = spec.clone();
        self.touched += 1;
        let position = vector(spec.get("position"), Vector3::new(0.0, 0.0, 5.0));
        let up = vector(spec.get("up"), Vector3::Y);
        self.look_at = vector(spec.get("look_at"), Vector3::ZERO);
        let (near, far) = (num(spec, "near", 0.1), num(spec, "far", 1000.0));
        self.eye = if word(spec, "type", "perspective") == "orthographic" {
            // `size` is the height seen; the width follows the canvas.
            let half = num(spec, "size", 10.0) / 2.0;
            let mut c = OrthographicCamera::new(-half, half, half, -half, near, far);
            c.position = position;
            c.up = up;
            c.look_at(self.look_at);
            Eye::Orthographic(c)
        } else {
            let mut c = PerspectiveCamera::new(num(spec, "fov", 50.0), 0.0, near, far);
            c.position = position;
            c.up = up;
            c.look_at(self.look_at);
            Eye::Perspective(c)
        };
    }

    /// An orthographic camera keeps the height it was given: its width follows the canvas.
    pub fn fit(&mut self, aspect: f32) {
        if let Eye::Orthographic(c) = &mut self.eye {
            let half = (c.top - c.bottom).abs() / 2.0;
            c.left = -half * aspect;
            c.right = half * aspect;
        }
    }

    fn apply_lights(&mut self, spec: &Json) {
        if *spec == self.lights_spec {
            return;
        }
        self.lights_spec = spec.clone();
        self.touched += 1;
        for id in self.lights.drain(..) {
            self.scene.remove(id);
        }
        // Without `lights`, a scene is lit all the same: a soft light from
        // everywhere and a sun. `lights: []` is the dark.
        let default =
            [json!({ "type": "ambient", "intensity": 0.6 }), json!({ "type": "directional", "position": [3, 6, 4], "intensity": 2.5 })];
        let lights: &[Json] = match spec {
            Json::Array(l) => l,
            _ => &default,
        };
        for l in lights {
            let c = color(l.get("color"), Color::WHITE);
            let target = vector(l.get("target"), Vector3::ZERO);
            let light = match word(l, "type", "directional") {
                "ambient" => AmbientLight::new(c, num(l, "intensity", 1.0)),
                "hemisphere" => {
                    HemisphereLight::new(color(l.get("sky"), c), color(l.get("ground"), Color::hex(0x444444)), num(l, "intensity", 1.0))
                }
                "point" => {
                    let mut p = PointLight::new(c, num(l, "intensity", 50.0));
                    if let active::scene::Light::Point { distance, decay, .. } = &mut p {
                        *distance = num(l, "distance", 0.0);
                        *decay = num(l, "decay", 2.0);
                    }
                    p
                }
                "spot" => {
                    let mut s = SpotLight::aimed(
                        c,
                        num(l, "intensity", 50.0),
                        num(l, "angle", std::f32::consts::FRAC_PI_3),
                        num(l, "penumbra", 0.0),
                        target,
                    );
                    if let active::scene::Light::Spot { distance, decay, .. } = &mut s {
                        *distance = num(l, "distance", 0.0);
                        *decay = num(l, "decay", 2.0);
                    }
                    s
                }
                _ => {
                    let mut d = DirectionalLight::new(c, num(l, "intensity", 1.0));
                    if let active::scene::Light::Directional { target: t, .. } = &mut d {
                        *t = target;
                    }
                    d
                }
            };
            let id = self.scene.add(light);
            let object = &mut self.scene[id];
            object.position = vector(l.get("position"), Vector3::new(0.0, 1.0, 0.0));
            object.cast_shadow = flag(l, "shadow", false);
            self.lights.push(id);
        }
    }

    fn apply_meshes(&mut self, meshes: &[Json]) {
        let mut order = Vec::with_capacity(meshes.len());
        for (i, spec) in meshes.iter().enumerate() {
            let id = match spec.get("id") {
                Some(Json::String(s)) => s.clone(),
                Some(Json::Number(n)) => n.to_string(),
                // Without a name, a mesh is known by its place in the list.
                _ => format!("#{i}"),
            };
            if order.contains(&id) {
                continue;
            }
            match self.entries.remove(&id) {
                None => {
                    let entry = self.make(spec);
                    self.entries.insert(id.clone(), entry);
                    self.touched += 1;
                }
                Some(mut entry) => {
                    if entry.spec != *spec {
                        self.change(&mut entry, spec);
                        entry.spec = spec.clone();
                        self.touched += 1;
                    }
                    self.entries.insert(id.clone(), entry);
                }
            }
            order.push(id);
        }
        let gone: Vec<String> = self.entries.keys().filter(|k| !order.contains(k)).cloned().collect();
        for id in gone {
            if let Some(entry) = self.entries.remove(&id) {
                self.scene.remove(entry.object);
                if let Some(b) = entry.body {
                    self.physics.remove(b);
                }
                self.touched += 1;
            }
        }
        self.order = order;
    }

    fn shared_geometry(&mut self, spec: &Json) -> Geometry {
        // Meshes described with the same geometry share one, uploaded once.
        let key = spec.to_string();
        if self.geometries.len() > 256 {
            self.geometries.clear();
        }
        self.geometries.entry(key).or_insert_with(|| geometry(spec)).clone()
    }

    fn texture(&mut self, url: &str) -> Texture {
        self.textures.entry(url.to_string()).or_insert_with(|| Texture::from_url(url)).clone()
    }

    fn material(&mut self, spec: &Json) -> Material {
        let c = color(spec.get("color"), Color::WHITE);
        let map = spec.get("map").and_then(Json::as_str).map(|url| self.texture(url));
        let mut material: Material = match word(spec, "type", "standard") {
            "basic" => {
                let mut m = MeshBasicMaterial::new();
                m.map = map;
                m.into()
            }
            "lambert" => {
                let mut m = MeshLambertMaterial::new().emissive(color(spec.get("emissive"), Color::BLACK));
                m.map = map;
                m.into()
            }
            "normal" => MeshNormalMaterial::new().into(),
            _ => {
                let mut m = MeshStandardMaterial::new()
                    .roughness(num(spec, "roughness", 0.5).clamp(0.0, 1.0))
                    .metalness(num(spec, "metalness", 0.0).clamp(0.0, 1.0))
                    .emissive(color(spec.get("emissive"), Color::BLACK))
                    .flat_shading(flag(spec, "flat", false));
                m.map = map;
                m.into()
            }
        };
        let surface = material.surface_mut();
        surface.color = c;
        surface.opacity = num(spec, "opacity", 1.0).clamp(0.0, 1.0);
        surface.transparent = surface.opacity < 1.0;
        surface.wireframe = flag(spec, "wireframe", false);
        surface.side = match word(spec, "side", "front") {
            "double" => Side::Double,
            "back" => Side::Back,
            _ => Side::Front,
        };
        material
    }

    fn make(&mut self, spec: &Json) -> Entry {
        let geometry = self.shared_geometry(spec.get("geometry").unwrap_or(&Json::Null));
        let material = self.material(spec.get("material").unwrap_or(&Json::Null));
        let object = self.scene.add(Mesh::new(geometry, material));
        let mut entry = Entry { object, spec: spec.clone(), body: None, force: Vector3::ZERO, torque: Vector3::ZERO, target: None };
        self.place(&entry, spec);
        self.embody(&mut entry, spec, None);
        entry
    }

    /// The place, the size and the shadows of a mesh, as described.
    fn place(&mut self, entry: &Entry, spec: &Json) {
        let object = &mut self.scene[entry.object];
        object.position = vector(spec.get("position"), Vector3::ZERO);
        let r = vector(spec.get("rotation"), Vector3::ZERO);
        object.rotation = Euler::new(r.x, r.y, r.z);
        object.scale = vector(spec.get("scale"), Vector3::ONE);
        object.visible = flag(spec, "visible", true);
        object.cast_shadow = flag(spec, "cast_shadow", true);
        object.receive_shadow = flag(spec, "receive_shadow", true);
    }

    /// Gives a mesh the body of its description (or takes it away). With the
    /// description before, only what changed is given to the body.
    fn embody(&mut self, entry: &mut Entry, spec: &Json, before: Option<&Json>) {
        let wanted = match spec.get("body") {
            Some(Json::Bool(true)) => Some(json!({})),
            Some(b @ Json::Object(_)) => Some(b.clone()),
            _ => None,
        };
        let Some(b) = wanted else {
            if let Some(id) = entry.body.take() {
                self.physics.remove(id);
            }
            entry.force = Vector3::ZERO;
            entry.torque = Vector3::ZERO;
            return;
        };
        let was = before.and_then(|s| match s.get("body") {
            Some(Json::Bool(true)) => Some(json!({})),
            Some(b @ Json::Object(_)) => Some(b.clone()),
            _ => None,
        });
        let object = &self.scene[entry.object];
        let (position, rotation, scale) = (object.position, Quaternion::from_euler(object.rotation), object.scale);
        let (shape, flat) = match object.mesh() {
            Some(mesh) => (collider(&mesh.geometry).scaled(scale), mesh.geometry.is_flat()),
            None => return,
        };
        let kind = body_kind(&b, flat);
        let changed = |key: &str| was.as_ref().map(|w| w.get(key) != b.get(key)).unwrap_or(true);
        let fresh = entry.body.is_none() || was.is_none();
        if fresh {
            if let Some(id) = entry.body.take() {
                self.physics.remove(id);
            }
            entry.body = Some(self.physics.add(Body::new(kind, shape).at(position).turned(rotation)));
        }
        let Some(body) = entry.body.and_then(|id| self.physics.body_mut(id)) else { return };
        if !fresh {
            let shape_changed =
                before.map(|s| s.get("geometry") != spec.get("geometry") || s.get("scale") != spec.get("scale")).unwrap_or(false);
            if shape_changed {
                body.set_collider(shape);
            }
            if body.kind != kind {
                body.kind = kind;
                body.wake_up();
            }
        }
        // The mass follows the volume (density 1) unless one of them is given.
        if fresh || changed("mass") || changed("density") {
            match (b.get("mass").and_then(number), b.get("density").and_then(number)) {
                (Some(m), _) if m > 0.0 => body.set_mass(m),
                (_, Some(d)) if d > 0.0 => body.set_density(d),
                _ => body.set_density(1.0),
            }
        }
        if changed("velocity") {
            body.linear_velocity = vector(b.get("velocity"), Vector3::ZERO);
            body.wake_up();
        }
        if changed("angular_velocity") {
            body.angular_velocity = vector(b.get("angular_velocity"), Vector3::ZERO);
            body.wake_up();
        }
        body.restitution = num(&b, "restitution", 0.2).max(0.0);
        body.friction = num(&b, "friction", 0.5).max(0.0);
        body.rolling_friction = num(&b, "rolling_friction", 0.01).max(0.0);
        body.linear_damping = num(&b, "damping", 0.0).max(0.0);
        body.angular_damping = num(&b, "angular_damping", 0.0).max(0.0);
        let gravity_scale = num(&b, "gravity_scale", 1.0);
        if body.gravity_scale != gravity_scale {
            body.gravity_scale = gravity_scale;
            body.wake_up();
        }
        entry.force = vector(b.get("force"), Vector3::ZERO);
        entry.torque = vector(b.get("torque"), Vector3::ZERO);
    }

    fn change(&mut self, entry: &mut Entry, spec: &Json) {
        let before = entry.spec.clone();
        let differs = |key: &str| before.get(key) != spec.get(key);
        if differs("geometry") {
            let geometry = self.shared_geometry(spec.get("geometry").unwrap_or(&Json::Null));
            if let Some(mesh) = self.scene[entry.object].mesh_mut() {
                mesh.geometry = geometry;
            }
        }
        if differs("material") {
            let material = self.material(spec.get("material").unwrap_or(&Json::Null));
            if let Some(mesh) = self.scene[entry.object].mesh_mut() {
                mesh.material = material;
            }
        }
        // A body goes where the physics takes it: only a place that the
        // description changed is given back to the mesh.
        let moved = differs("position") || differs("rotation");
        let has_body = entry.body.is_some() && matches!(spec.get("body"), Some(Json::Bool(true) | Json::Object(_)));
        if !has_body {
            self.place(entry, spec);
        } else {
            let pose = {
                let o = &self.scene[entry.object];
                (o.position, o.rotation)
            };
            self.place(entry, spec);
            if !moved {
                let o = &mut self.scene[entry.object];
                o.position = pose.0;
                o.rotation = pose.1;
            }
        }
        if has_body && moved {
            let object = &self.scene[entry.object];
            let (position, rotation) = (object.position, Quaternion::from_euler(object.rotation));
            if let Some(body) = entry.body.and_then(|id| self.physics.body_mut(id)) {
                if body.kind == BodyKind::Kinematic {
                    // It reaches its new place during the next step, pushing what is there.
                    entry.target = Some((position, rotation));
                    let o = &mut self.scene[entry.object];
                    o.position = body.position;
                    o.rotation = euler(body.rotation);
                } else {
                    body.position = position;
                    body.rotation = rotation;
                    body.wake_up();
                }
            }
        }
        self.embody(entry, spec, Some(&before));
    }

    /// Moves the bodies by `dt` seconds (at most a thirtieth of a second),
    /// and the meshes with them.
    pub fn step(&mut self, dt: f32) {
        if self.paused || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(MAX_STEP);
        self.time += f64::from(dt);
        if self.physics.is_empty() {
            return;
        }
        for entry in self.entries.values_mut() {
            let Some(body) = entry.body.and_then(|id| self.physics.body_mut(id)) else { continue };
            if entry.force != Vector3::ZERO {
                body.apply_force(entry.force);
            }
            if entry.torque != Vector3::ZERO {
                body.apply_torque(entry.torque);
            }
            if body.kind == BodyKind::Kinematic {
                match entry.target {
                    Some((position, rotation)) => {
                        let to = position + rotation * body.collider().center_of_mass();
                        body.linear_velocity = (to - body.center_of_mass()) / dt;
                        body.angular_velocity = turn_rate(body.rotation, rotation, dt);
                    }
                    None => {
                        body.linear_velocity = Vector3::ZERO;
                        body.angular_velocity = Vector3::ZERO;
                    }
                }
            }
        }
        self.physics.step(dt);
        for entry in self.entries.values_mut() {
            let Some(body) = entry.body.and_then(|id| self.physics.body(id)) else { continue };
            if body.kind == BodyKind::Static {
                continue;
            }
            let (position, rotation) = match (body.kind, entry.target.take()) {
                // It is where the description put it, to the last digit.
                (BodyKind::Kinematic, Some(target)) => target,
                _ => (body.position, body.rotation),
            };
            let object = &mut self.scene[entry.object];
            object.position = position;
            object.rotation = euler(rotation);
        }
        let events: Vec<CollisionEvent> = self.physics.events().to_vec();
        for event in events {
            let (a, b, kind) = match event {
                CollisionEvent::Started(a, b) => (a, b, "start"),
                CollisionEvent::Ended(a, b) => (a, b, "end"),
            };
            if let (Some(a), Some(b)) = (self.id_of(a), self.id_of(b)) {
                self.collisions.push(json!({ "type": kind, "a": a, "b": b }));
            }
        }
    }

    fn id_of(&self, body: BodyId) -> Option<String> {
        self.entries.iter().find(|(_, e)| e.body == Some(body)).map(|(id, _)| id.clone())
    }

    /// The pairs of bodies that started or stopped touching since the last call:
    /// `{"type": "start", "a": "ball", "b": "floor"}`.
    pub fn take_collisions(&mut self) -> Vec<Json> {
        std::mem::take(&mut self.collisions)
    }

    /// Where the bodies asked for by the description (`report`) are:
    /// `{"ball": {"position": [x, y, z], "rotation": [x, y, z], "velocity": [...], "angular_velocity": [...], "sleeping": false}}`.
    pub fn report(&self) -> Json {
        let mut out = Map::new();
        if self.report == Report::Nothing {
            return Json::Object(out);
        }
        for id in &self.order {
            if let Report::These(ids) = &self.report {
                if !ids.contains(id) {
                    continue;
                }
            }
            let Some(entry) = self.entries.get(id) else { continue };
            let Some(body) = entry.body.and_then(|b| self.physics.body(b)) else { continue };
            let r = euler(body.rotation);
            out.insert(
                id.clone(),
                json!({
                    "position": array(body.position),
                    "rotation": array(Vector3::new(r.x, r.y, r.z)),
                    "velocity": array(body.linear_velocity),
                    "angular_velocity": array(body.angular_velocity),
                    "sleeping": body.is_sleeping(),
                }),
            );
        }
        Json::Object(out)
    }

    /// A push on a body (an impulse, in N·s): false when no mesh of that name has a body.
    pub fn push(&mut self, id: &str, impulse: Vector3) -> bool {
        match self.entries.get(id).and_then(|e| e.body).and_then(|b| self.physics.body_mut(b)) {
            Some(body) => {
                body.apply_impulse(impulse);
                true
            }
            None => false,
        }
    }

    /// The mesh under a point of the canvas (`x` and `y` from -1 to 1, `y`
    /// up), nearest first: `{"id": "ball", "point": [x, y, z], "distance": d}`.
    /// A ball is hit as a ball; any other mesh, as the box around it.
    pub fn pick(&self, x: f32, y: f32, aspect: f32) -> Option<Json> {
        let world = self.eye.world_matrix();
        let inverse = (self.eye.projection(aspect) * world.inverse()).inverse();
        let near = Vector3::new(x, y, -1.0).apply_matrix4(&inverse);
        let far = Vector3::new(x, y, 1.0).apply_matrix4(&inverse);
        let direction = (far - near).normalize();
        let mut best: Option<(f32, &str, Vector3)> = None;
        for id in &self.order {
            let Some(entry) = self.entries.get(id) else { continue };
            let object = &self.scene[entry.object];
            let Some(mesh) = object.mesh().filter(|_| object.visible) else { continue };
            let to_local = self.scene.world_matrix(entry.object).inverse();
            let origin = near.apply_matrix4(&to_local);
            let towards = (near + direction).apply_matrix4(&to_local) - origin;
            let is_ball = matches!(entry.spec.get("geometry").map(|g| word(g, "type", "box")), Some("sphere"));
            let radius = entry.spec.get("geometry").map(|g| num(g, "radius", 0.5)).unwrap_or(0.5);
            let t = if is_ball { ray_ball(origin, towards, radius) } else { ray_box(origin, towards, mesh.geometry.bounding_box()) };
            // `t` counts in lengths of `direction`, which is one unit of the world.
            if let Some(t) = t.filter(|t| best.as_ref().map(|b| *t < b.0).unwrap_or(true)) {
                best = Some((t, id, near + direction * t));
            }
        }
        best.map(|(t, id, point)| json!({ "id": id, "point": array(point), "distance": (f64::from(t) * 1e5).round() / 1e5 }))
    }
}

/// Where a ray enters a ball centered on the origin, in lengths of `d`.
fn ray_ball(o: Vector3, d: Vector3, radius: f32) -> Option<f32> {
    let a = d.dot(d);
    let b = 2.0 * o.dot(d);
    let c = o.dot(o) - radius * radius;
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 || a == 0.0 {
        return None;
    }
    let root = disc.sqrt();
    let (t0, t1) = ((-b - root) / (2.0 * a), (-b + root) / (2.0 * a));
    [t0, t1].into_iter().find(|t| *t >= 0.0)
}

/// Where a ray enters a box, in lengths of `d`.
fn ray_box(o: Vector3, d: Vector3, (min, max): (Vector3, Vector3)) -> Option<f32> {
    let (mut near, mut far) = (0.0f32, f32::INFINITY);
    for (o, d, lo, hi) in [(o.x, d.x, min.x, max.x), (o.y, d.y, min.y, max.y), (o.z, d.z, min.z, max.z)] {
        // A flat mesh (a plane) is given a little thickness.
        let (lo, hi) = if hi - lo < 1e-4 { (lo - 1e-3, hi + 1e-3) } else { (lo, hi) };
        if d.abs() < 1e-9 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo - o) / d, (hi - o) / d);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
        if near > far {
            return None;
        }
    }
    Some(near)
}

#[cfg(test)]
mod tests;
