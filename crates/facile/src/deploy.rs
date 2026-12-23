//! `facile deploy docker|github` (or `facile make:deploy ...`): the files a
//! deployment needs, written next to `app.ry` when it does not have them
//! yet. Nothing is sent anywhere: what to run next is printed.

use std::path::Path;

use crate::scaffold::{DOCKER, GITHUB};

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

pub fn usage() -> String {
    tr(
        "  facile deploy docker     Dockerfile, .dockerignore, .env.example: an image that runs the application
  facile deploy github     the same, with a GitHub Actions workflow: each push is checked and tested,
                           the green branches are merged into the default branch

A file that exists is kept as it is. `facile make:deploy docker` says the same.",
        "  facile deploy docker     Dockerfile, .dockerignore, .env.example : une image qui fait tourner l'application
  facile deploy github     la même chose, avec un workflow GitHub Actions : chaque push est vérifié et testé,
                           les branches vertes sont fusionnées dans la branche par défaut

Un fichier qui existe est gardé tel quel. `facile make:deploy docker` dit la même chose.",
    )
}

/// Whether the application keeps data: a model, or accounts. The container
/// is then given a volume for them.
fn has_data(app: &str) -> bool {
    app.lines().filter(|l| !l.trim_start().starts_with('#')).any(|l| l.contains("models(") || l.contains("auth.accounts("))
}

/// Writes the files of `target` in the current folder, which holds `app.ry`.
pub fn run(target: Option<&str>) -> Result<(), String> {
    let Some(target) = target else {
        println!("{}", usage());
        return Ok(());
    };
    let root = Path::new(".");
    let Ok(app) = std::fs::read_to_string(root.join("app.ry")) else {
        return Err(tr(
            "no app.ry here: run `facile deploy` in the folder of the application (`facile new my-app` makes one)",
            "pas d'app.ry ici : lancez `facile deploy` dans le dossier de l'application (`facile new mon-app` en crée une)",
        ));
    };
    let files: Vec<(&str, &str)> = match target {
        "docker" => DOCKER.to_vec(),
        "github" => DOCKER.iter().chain(GITHUB).copied().collect(),
        other => {
            return Err(tr(
                &format!("`{other}` is not a place `facile deploy` knows: docker or github\n\n{}", usage()),
                &format!("`{other}` n'est pas un endroit que `facile deploy` connaît : docker ou github\n\n{}", usage()),
            ))
        }
    };
    // The name of the folder, as `facile new` gave it.
    let name = std::env::current_dir()
        .ok()
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string()))
        .filter(|n| crate::scaffold::valid_name(n))
        .unwrap_or_else(|| "app".to_string());
    let data = has_data(&app);
    for (path, content) in files {
        let file = root.join(path);
        if file.exists() {
            println!("{}", tr(&format!("= {path} (already there, kept)"), &format!("= {path} (déjà là, gardé)")));
            continue;
        }
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&file, content.replace("{{name}}", &name)).map_err(|e| format!("{}: {e}", file.display()))?;
        println!("✓ {path}");
    }
    let image = crate::scaffold::image_name(&name);
    let volume = if data { format!(" -v {image}-data:/app/data") } else { String::new() };
    let next = match target {
        "docker" => tr(
            &format!("\nThen:\n  docker build -t {image} .\n  docker run -p 3000:3000{volume} {image}       http://localhost:3000\n\nThe same image runs on any Docker host; give it there `-e APP_KEY=...` (`openssl rand -base64 48`), the key that signs sessions and logins.\n"),
            &format!("\nEnsuite :\n  docker build -t {image} .\n  docker run -p 3000:3000{volume} {image}       http://localhost:3000\n\nLa même image tourne sur n'importe quel hôte Docker ; donnez-lui là-bas `-e APP_KEY=...` (`openssl rand -base64 48`), la clé qui signe les sessions et les connexions.\n"),
        ),
        _ => tr(
            "\nThen, commit these files and push them to GitHub: each push is checked and tested, and the\ngreen branches are merged into the default branch. Nothing is deployed: the Dockerfile runs\nthe application on the host you choose.\n",
            "\nEnsuite, commitez ces fichiers et poussez-les sur GitHub : chaque push est vérifié et testé, et les\nbranches vertes sont fusionnées dans la branche par défaut. Rien n'est déployé : le Dockerfile fait\ntourner l'application chez l'hébergeur que vous choisissez.\n",
        ),
    };
    print!("{next}");
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn data_is_a_model_or_accounts() {
        assert!(!super::has_data("app(\"x\")\n  |> on_get(\"/\" home)\n# |> models([a])\n"));
        assert!(super::has_data("app(\"x\")\n  |> models([post.posts])\n"));
        assert!(super::has_data("app(\"x\")\n  |> auth.accounts()\n"));
    }

    #[test]
    fn the_image_has_a_name_docker_takes() {
        let image = crate::scaffold::image_name;
        assert_eq!((image("my-app"), image("todo_list"), image("Shop")), ("my-app".into(), "todo_list".into(), "shop".into()));
        assert_eq!((image("My__Shop--2"), image("a-_b_-")), ("my_shop-2".into(), "a-b".into()));
    }
}
