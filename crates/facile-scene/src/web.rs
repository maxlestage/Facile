//! The browser side: a [`World`] drawn in a canvas by Active's WebGL 2
//! renderer. `facile.js` makes one `Scene3d` for each `scene3d` of a page,
//! gives it the descriptions as they come, and calls `frame` before each
//! repaint.

use active::scene::{device_pixel_ratio, OrbitControls, Renderer};
use serde_json::{json, Value as Json};
use wasm_bindgen::prelude::*;

use crate::{Eye, World};

#[wasm_bindgen]
pub struct Scene3d {
    world: World,
    renderer: Renderer,
    canvas: web_sys::Element,
    controls: Option<OrbitControls>,
}

fn parse(description: &str) -> Json {
    serde_json::from_str(description).unwrap_or(Json::Null)
}

#[wasm_bindgen]
impl Scene3d {
    /// A scene drawn in `canvas`, from its first description (JSON). Fails
    /// when the browser has no WebGL 2.
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: web_sys::HtmlCanvasElement, description: &str) -> Result<Scene3d, JsValue> {
        let canvas: web_sys::Element = canvas.into();
        let mut renderer = Renderer::new(&canvas).map_err(|e| JsValue::from_str(&e))?;
        // Sharp on dense screens, without drawing four times the pixels for nothing.
        renderer.set_pixel_ratio(device_pixel_ratio().min(2.0));
        let mut scene = Scene3d { world: World::new(), renderer, canvas, controls: None };
        scene.update(description);
        Ok(scene)
    }

    /// A new description: only what changed is touched.
    pub fn update(&mut self, description: &str) {
        let look_at = self.world.look_at();
        let eye = self.world.eye().clone();
        self.world.apply(&parse(description));
        match (self.world.orbit(), self.controls.is_some()) {
            (true, false) => {
                let mut controls = OrbitControls::new(&self.canvas);
                controls.target = self.world.look_at();
                self.controls = Some(controls);
            }
            (false, true) => self.controls = None,
            _ => {}
        }
        // A camera the description moved starts again from there.
        if let Some(controls) = &mut self.controls {
            if *self.world.eye() != eye || self.world.look_at() != look_at {
                controls.target = self.world.look_at();
            }
        }
    }

    /// Moves the bodies by `dt` seconds, then draws. With `tell`, answers what
    /// happened, as JSON: `{"time", "dt", "bodies": {...}, "collisions": [...]}`.
    pub fn frame(&mut self, dt: f64, tell: bool) -> String {
        self.world.step(dt as f32);
        if let Some(controls) = &mut self.controls {
            match self.world.eye_mut() {
                Eye::Perspective(c) => controls.update(c),
                Eye::Orthographic(c) => controls.update(c),
            };
        }
        let aspect = self.renderer.aspect();
        self.world.fit(aspect);
        self.renderer.render(self.world.scene(), self.world.eye());
        let collisions = self.world.take_collisions();
        if !tell {
            return String::new();
        }
        json!({ "time": (self.world.time() * 1e4).round() / 1e4, "dt": dt.min(1.0 / 30.0), "bodies": self.world.report(), "collisions": collisions })
            .to_string()
    }

    /// The mesh under a point of the canvas (`x` and `y` from -1 to 1, `y`
    /// up), as JSON; an empty text when there is none.
    pub fn pick(&mut self, x: f32, y: f32) -> String {
        let aspect = self.renderer.aspect();
        self.world.pick(x, y, aspect).map(|hit| hit.to_string()).unwrap_or_default()
    }

    /// A push on a body (an impulse, in N·s).
    pub fn push(&mut self, id: &str, x: f32, y: f32, z: f32) -> bool {
        self.world.push(id, active::scene::Vector3::new(x, y, z))
    }
}
