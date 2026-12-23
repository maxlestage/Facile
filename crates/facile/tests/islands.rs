//! Islands that share their data, and 3D scenes, as the server sees them:
//! the pages of `tests/apps/islands`, the 3D module served only where a
//! scene is, the application installed for offline use, and the mistakes of
//! a description told when the page is computed. What runs in the browser is
//! tested by `tests/browser/shared.cjs` and `tests/browser/scene.cjs`; the
//! scene and its physics, without a browser, by `crates/facile-scene`.

mod support;

use std::path::PathBuf;
use std::process::Command;

use support::*;

fn islands_app() -> PathBuf {
    apps().join("islands")
}

/// The address of the WebAssembly of the 3D module, as its JavaScript names it.
fn wasm_url(scene_js: &str) -> String {
    let line = scene_js.lines().rev().find(|l| l.starts_with("export const wasmUrl")).expect("scene.js names its WebAssembly");
    line.split('"').nth(1).unwrap().to_string()
}

/// The message of an error page, as `facile dev` gives it to a request that is not a browser's.
fn told(body: &str) -> String {
    let json: serde_json::Value = serde_json::from_str(body).unwrap_or_else(|_| panic!("not JSON: {body}"));
    json["error"].as_str().unwrap_or_default().to_string()
}

#[test]
fn a_scene_is_an_empty_canvas_and_its_module_is_served_apart() {
    with_folder("islands", None, |rt| {
        // The page of a scene: the server writes the canvas, without the scene, and announces the module.
        let a = get(rt, "/fall");
        assert_eq!(a.status, 200);
        assert!(
            a.body.contains(
                "<canvas class=\"stage\" style=\"display: block; width: 640px; height: 400px\" aria-label=\"A ball that falls on a floor\" tabindex=\"0\" data-scene3d=\"\"></canvas>"
            ),
            "{}",
            a.body
        );
        assert!(!a.body.contains("sphere") && !a.body.contains("on_frame") && !a.body.contains("meshes"), "{}", a.body);
        assert!(a.body.contains(
            "<link rel=\"modulepreload\" href=\"/_facile/facile.js\">\n<link rel=\"modulepreload\" href=\"/_facile/scene.js\">\n"
        ));
        // The policy of the shield, as for every page: nothing more is allowed for 3D.
        let policy = a.header("content-security-policy").unwrap();
        assert!(policy.contains("script-src 'self' 'wasm-unsafe-eval';"), "{policy}");
        assert!(!policy.contains("'unsafe-eval'"), "{policy}");
        // A canvas that was given a style keeps it; without one (nor a class), it has a size.
        let a = get(rt, "/orbit");
        assert!(a.body.contains("<canvas style=\"display: block; width: 480px; height: 320px\" data-scene3d=\"\"></canvas>"), "{}", a.body);

        // Pages without a scene say nothing of the module.
        for path in ["/", "/cart"] {
            let a = get(rt, path);
            assert_eq!(a.status, 200);
            assert!(a.body.contains("/_facile/facile.js") && !a.body.contains("scene"), "{path}: {}", a.body);
        }

        // The module: its JavaScript, which names its WebAssembly by its content.
        let js = get(rt, "/_facile/scene.js");
        assert_eq!((js.status, js.header("content-type")), (200, Some("text/javascript; charset=utf-8")));
        assert_eq!(js.header("cache-control"), Some("public, max-age=3600"));
        assert!(js.body.contains("export class Scene3d"), "the class the page uses");
        let url = wasm_url(&js.body);
        assert!(url.starts_with("/_facile/scene.") && url.ends_with(".wasm") && url.len() == "/_facile/scene..wasm".len() + 10, "{url}");
        let wasm = rt.respond(&facile::testing::request("GET", &url, &[], ""));
        let head = String::from_utf8_lossy(&wasm[..wasm.len().min(600)]).to_string();
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert!(head.contains("content-type: application/wasm\r\n"), "{head}");
        assert!(head.contains("cache-control: public, max-age=31536000, immutable\r\n"), "{head}");
        let body = wasm.windows(4).position(|w| w == b"\r\n\r\n").map(|i| &wasm[i + 4..]).unwrap();
        assert!(body.starts_with(b"\0asm") && body.len() > 100_000, "{} bytes", body.len());
        // Another name is another file: not this one.
        assert_eq!(get(rt, "/_facile/scene.0000000000.wasm").status, 404);
        assert_eq!(get(rt, "/_facile/scene.wasm").status, 404);
    });
}

#[test]
fn the_page_of_an_island_with_shared_data_is_computed_without_its_effects() {
    with_folder("islands", None, |rt| {
        // On the server, `query` and `watch` are left out: the first view is the state of `init`.
        let a = get(rt, "/");
        assert!(a.body.contains("<p class=\"count\" data-loads=\"0\">?</p>"), "{}", a.body);
        assert!(a.body.contains("<section class=\"tasks\" data-loads=\"0\">"), "{}", a.body);
        assert!(a.body.contains("<p class=\"broken\">waiting</p>"), "{}", a.body);
        let a = get(rt, "/cart");
        assert!(a.body.contains("<p class=\"badge\" data-told=\"0\">0</p>"), "{}", a.body);
        // The data itself comes from the API the islands ask.
        let a = get(rt, "/api/tasks");
        assert_eq!(a.status, 200);
        assert!(a.body.contains("\"title\":\"Read the guide\"") && a.body.contains("\"title\":\"Write a page\""), "{}", a.body);
        let a = get(rt, "/api/broken");
        assert_eq!((a.status, a.body.as_str()), (503, "{\"error\":\"the kitchen is closed\"}"));
    });
}

#[test]
fn a_page_with_a_scene_is_kept_like_any_page_that_reads_nothing() {
    // A scene and the effects of an island read neither the request nor the
    // clock: their page can be computed once and given again.
    let app = r#"
use client/spin

fn home(req) = page({title: "Spin"} [island(spin.component {})])

fn clock(req) = page({title: "Clock"} [p(text(time())) island(spin.component {})])

app("Spin") |> on_get("/" home) |> on_get("/clock" clock)
"#;
    let spin = r##"
type Message = Loaded(result) | Kept(saved)

fn init(props) = with_effects({turn: 0.5} [query("spin" "/api/spin" Loaded {stale: 5}) watch("spin" Kept)])

fn view(state) = scene3d({
  camera: {position: [0 1 4]}
  lights: [{type: :ambient}]
  meshes: [{id: "cube" geometry: {type: :box size: [1 1 1]} rotation: [0 state.turn 0] material: {color: "#e4572e"}}]
})

component = {name: "spin" init view}
"##;
    with_app("scene-pure", &[("app.ry", app), ("client/spin.ry", spin)], |rt| {
        let first = get(rt, "/");
        assert_eq!(first.status, 200);
        assert!(!facile::facile_core::util::was_impure(), "the page of a scene read something");
        assert!(
            first.body.contains("<canvas style=\"display: block; width: 100%; height: 360px\" data-scene3d=\"\"></canvas>"),
            "{}",
            first.body
        );
        assert_eq!(get(rt, "/").body, first.body);
        // The same island on a page that reads the clock: that page is not kept.
        assert_eq!(get(rt, "/clock").status, 200);
        assert!(facile::facile_core::util::was_impure());
    });
}

#[test]
fn a_mistake_in_a_scene_is_told_when_the_page_is_computed() {
    let app = r#"
use client/wrong

fn home(req) = page({title: "Wrong"} [island(wrong.component {})])

app("Wrong") |> on_get("/" home)
"#;
    let cases: [(&str, &str); 4] = [
        (
            "meshes: [{geometry: {type: :cube}}]",
            "`meshes[0].geometry.type` is one of `:box`, `:sphere`, `:plane`, `:cylinder`, `:cone`, `:torus`, not :cube",
        ),
        ("mesh: []", "a scene has no `mesh`; it takes"),
        ("camera: {position: [0 1]}", "`camera.position` is 3 numbers, like `[0 1.5 0]`"),
        ("meshes: [{id: \"a\"} {id: \"a\"}]", "two meshes are named `\"a\"`: give each mesh its own `id`"),
    ];
    for (i, (scene, wanted)) in cases.into_iter().enumerate() {
        let component =
            format!("fn init(props) = {{}}\n\nfn view(state) = scene3d({{{scene}}})\n\ncomponent = {{name: \"wrong\" init view}}\n");
        with_app(&format!("scene-wrong-{i}"), &[("app.ry", app), ("client/wrong.ry", &component)], move |rt| {
            let a = get(rt, "/");
            assert_eq!(a.status, 500, "{scene}");
            assert!(told(&a.body).contains(&format!("scene3d: {wanted}")), "{wanted}\n{}", a.body);
        });
    }
}

#[test]
fn shared_data_effects_say_what_to_write() {
    // An effect is checked where it is written: on the server too, when `init` asks for it.
    let app = r#"
use client/asks

fn home(req) = page({title: "Asks"} [island(asks.component {})])

app("Asks") |> on_get("/" home)
"#;
    let cases: [(&str, &str); 7] = [
        (
            "query(\"tasks\" \"/api/tasks\" Loaded {stale: \"long\"})",
            "query: `stale` is a number of seconds, like `{stale: 30}`, not \"long\"",
        ),
        ("query(\"tasks\" \"/api/tasks\" Loaded {fresh: 30})", "query: unknown option `fresh`; it takes `stale`"),
        ("query(\"tasks\" \"/api/tasks\" Loaded 30)", "query: its options are a record: `{stale: ...}`, not 30"),
        ("mutate(:post \"/api/tasks\" {} Loaded {invalidates: 3})", "mutate: `invalidates` is a key or a list of keys"),
        ("mutate(:post \"/api/tasks\" {} Loaded {reloads: [\"tasks\"]})", "mutate: unknown option `reloads`; it takes `invalidates`"),
        ("invalidate([1 2])", "invalidate: its argument is a key or a list of keys"),
        ("push3d(\"ball\" [0 5])", "push3d: a push is three numbers, `[x y z]` (in N·s), not [0 5]"),
    ];
    for (i, (effect, wanted)) in cases.into_iter().enumerate() {
        let component = format!(
            "type Message = Loaded(result)\n\nfn init(props) = with_effects({{}}, [{effect}])\n\nfn view(state) = p(\"x\")\n\ncomponent = {{name: \"asks\" init view}}\n"
        );
        with_app(&format!("effects-wrong-{i}"), &[("app.ry", app), ("client/asks.ry", &component)], move |rt| {
            let a = get(rt, "/");
            assert_eq!(a.status, 500, "{effect}");
            assert!(told(&a.body).contains(wanted), "{wanted}\n{}", a.body);
        });
    }
}

#[test]
fn an_installed_application_keeps_the_3d_module_only_when_it_draws_a_scene() {
    let app = r#"
use client/widget

fn home(req) = page({title: "Home"} [island(widget.component {})])

app("Offline") |> on_get("/" home) |> pwa({name: "Offline"})
"#;
    let flat = "fn init(props) = {}\n\nfn view(state) = p(\"flat\")\n\ncomponent = {name: \"widget\" init view}\n";
    let deep = "fn init(props) = {}\n\nfn view(state) = scene3d({meshes: [{geometry: {type: :sphere}}]})\n\ncomponent = {name: \"widget\" init view}\n";
    let precache = |rt: &mut facile::runtime::Runtime| {
        let worker = get(rt, "/sw.js");
        assert_eq!(worker.status, 200);
        let line = worker.body.lines().find(|l| l.starts_with("const PRECACHE")).unwrap().to_string();
        let urls: Vec<String> = line
            .trim_start_matches("const PRECACHE = ")
            .trim_end_matches(';')
            .trim_matches(['[', ']'])
            .split(',')
            .map(|u| u.trim_matches('"').to_string())
            .collect();
        // Everything saved at installation exists: one missing file would cancel it.
        for url in &urls {
            assert_eq!(get(rt, url).status, 200, "{url}");
        }
        urls
    };
    with_app("pwa-flat", &[("app.ry", app), ("client/widget.ry", flat)], move |rt| {
        let urls = precache(rt);
        assert!(urls.contains(&"/_facile/facile.wasm".to_string()) && urls.contains(&"/_facile/client/widget.ry".to_string()), "{urls:?}");
        assert!(!urls.iter().any(|u| u.contains("scene")), "{urls:?}");
    });
    with_app("pwa-deep", &[("app.ry", app), ("client/widget.ry", deep)], move |rt| {
        let urls = precache(rt);
        assert!(urls.contains(&"/_facile/scene.js".to_string()), "{urls:?}");
        let js = get(rt, "/_facile/scene.js");
        assert!(urls.contains(&wasm_url(&js.body)), "{urls:?}");
    });
}

#[test]
fn the_tests_written_in_rythme_of_the_islands_pass_and_the_application_is_formatted() {
    let out = Command::new(env!("CARGO_BIN_EXE_facile"))
        .current_dir(islands_app())
        .args(["test", "--lang", "en"])
        .env_remove("DATABASE_URL")
        .env_remove("NUAGE_URL")
        .env_remove("APP_KEY")
        .output()
        .expect("facile runs");
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{said}");
    assert!(said.contains("1 file(s), 6 test(s): 6 passed, 0 failed"), "{said}");

    let out = Command::new(env!("CARGO_BIN_EXE_facile"))
        .current_dir(islands_app())
        .args(["check", "--lang", "en"])
        .output()
        .expect("facile runs");
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && said.contains("no problems found"), "{said}");
    // The names Facile adds hide nothing of Rythme, and the `update` each component defines is its own: not one warning.
    for name in ["query", "mutate", "invalidate", "set_query", "drop_query", "watch", "scene3d", "push3d", "update"] {
        assert!(!said.contains(&format!("`{name}` hides")), "{said}");
    }
    assert!(!said.contains("warning"), "{said}");

    // Every Rythme file of the application is written as `rythme fmt` writes it.
    let mut stack = vec![islands_app()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "ry") {
                let text = std::fs::read_to_string(&path).unwrap();
                let formatted =
                    facile::rythme::format::format(&text).unwrap_or_else(|_| panic!("{} cannot be read by the formatter", path.display()));
                assert_eq!(formatted, text, "{} is not formatted as `rythme fmt` formats it", path.display());
            }
        }
    }
}

/// The size the documentation gives for the modules the browser downloads is
/// the size of the files this build serves, compressed as the server sends them.
#[test]
fn the_documentation_says_what_the_modules_weigh() {
    use std::io::Write;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let megabytes = |bytes: usize| bytes as f64 / 1_000_000.0;
    let compressed = |file: &str| {
        let bytes = std::fs::read(root.join("assets").join(file)).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&bytes).unwrap();
        (megabytes(bytes.len()), megabytes(gz.finish().unwrap().len()))
    };
    // The number written just before `after`, with a point or a comma.
    let number_before = |text: &str, after: &str| -> f64 {
        let end = text.find(after).unwrap_or_else(|| panic!("`{after}` is not in the page"));
        let start = text[..end].rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).map_or(0, |i| i + 1);
        text[start..end].replace(',', ".").parse().unwrap_or_else(|_| panic!("no number before `{after}`"))
    };
    // With Brotli, as the server sends them in production (files over 1 MiB: quality 5).
    let squeezed = |file: &str| megabytes(facile::http::brotli(&std::fs::read(root.join("assets").join(file)).unwrap(), 5).len());
    let (raw, gz) = compressed("facile.wasm");
    let (_, scene) = compressed("scene.wasm");
    let (br, scene_br) = (squeezed("facile.wasm"), squeezed("scene.wasm"));
    for (page, unit, squeezed, before, brotli) in [
        ("en/islands.md", " MB", " compressed", " before compression", " with Brotli"),
        ("fr/islands.md", " Mo", " compressé", " avant compression", " avec Brotli"),
    ] {
        let text = std::fs::read_to_string(root.join("../../site/docs").join(page)).unwrap();
        let said = number_before(&text, &format!("{unit}{squeezed}"));
        assert!((said - gz).abs() <= 0.1, "{page} says {said}{unit}{squeezed}, facile.wasm is {gz:.2}");
        let said = number_before(&text, &format!("{unit}{before}"));
        assert!((said - raw).abs() <= 0.1, "{page} says {said}{unit}{before}, facile.wasm is {raw:.2}");
        // The 3D module, named after the first one in the same paragraph.
        let rest = &text[text.find(&format!("{unit}{squeezed}")).unwrap() + 1..];
        let said = number_before(rest, &format!("{unit}{squeezed}"));
        assert!((said - scene).abs() <= 0.1, "{page} says {said}{unit}{squeezed} for the 3D, scene.wasm is {scene:.2}");
        // What the browsers get: Brotli.
        let said = number_before(&text, &format!("{unit}{brotli}"));
        assert!((said - br).abs() <= 0.1, "{page} says {said}{unit}{brotli}, facile.wasm is {br:.2}");
        let rest = &text[text.find(&format!("{unit}{brotli}")).unwrap() + 1..];
        let said = number_before(rest, &format!("{unit}{brotli}"));
        assert!((said - scene_br).abs() <= 0.1, "{page} says {said}{unit}{brotli} for the 3D, scene.wasm is {scene_br:.2}");
    }
}

/// The site names the version of Facile in its header: this one.
#[test]
fn the_site_names_the_version_of_facile() {
    let texts = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/textes.ry")).unwrap();
    let version: Vec<&str> = env!("CARGO_PKG_VERSION").split('.').take(2).collect();
    let line = format!("version = \"{}\"", version.join("."));
    assert!(texts.lines().any(|l| l == line), "site/textes.ry must say `{line}`");
}
