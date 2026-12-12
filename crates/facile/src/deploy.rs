//! `facile deploy docker|heroku|github` (or `facile make:deploy ...`): the
//! files a deployment needs, written next to `app.ry` when it does not have
//! them yet. Nothing is sent anywhere: what to run next is printed.

use std::path::Path;

use crate::scaffold::{DOCKER, GITHUB, HEROKU};

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

pub fn usage() -> String {
    tr(
        "  facile deploy docker     Dockerfile, .dockerignore, .env.example: an image that runs the application
  facile deploy heroku     the same, with heroku.yml and app.json: `git push heroku main` deploys it
  facile deploy github     the same as heroku, with two GitHub Actions workflows: each push is
                           checked and tested, the green branches are merged and deployed to Heroku

A file that exists is kept as it is. `facile make:deploy heroku` says the same.",
        "  facile deploy docker     Dockerfile, .dockerignore, .env.example : une image qui fait tourner l'application
  facile deploy heroku     la même chose, avec heroku.yml et app.json : `git push heroku main` la déploie
  facile deploy github     la même chose que heroku, avec deux workflows GitHub Actions : chaque push est
                           vérifié et testé, les branches vertes sont fusionnées et déployées sur Heroku

Un fichier qui existe est gardé tel quel. `facile make:deploy heroku` dit la même chose.",
    )
}

/// Whether the application keeps data: a model, or accounts. Heroku then
/// gets its Postgres add-on (its disk is emptied at each start).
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
        "heroku" => DOCKER.iter().chain(HEROKU).copied().collect(),
        "github" => DOCKER.iter().chain(HEROKU).chain(GITHUB).copied().collect(),
        other => {
            return Err(tr(
                &format!("`{other}` is not a place `facile deploy` knows: docker, heroku or github\n\n{}", usage()),
                &format!("`{other}` n'est pas un endroit que `facile deploy` connaît : docker, heroku ou github\n\n{}", usage()),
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
        let mut content = content.replace("{{name}}", &name);
        if path == "app.json" && !data {
            // Nothing to keep: no database to pay for.
            content = content.lines().filter(|l| !l.contains("\"addons\"")).map(|l| format!("{l}\n")).collect();
        }
        std::fs::write(&file, content).map_err(|e| format!("{}: {e}", file.display()))?;
        println!("✓ {path}");
    }
    let addon = if data { "  heroku addons:create heroku-postgresql:essential-0\n" } else { "" };
    let next = match target {
        "docker" => tr(
            &format!("\nThen:\n  docker build -t {name} .\n  docker run -p 3000:3000 {name}       http://localhost:3000\n"),
            &format!("\nEnsuite :\n  docker build -t {name} .\n  docker run -p 3000:3000 {name}       http://localhost:3000\n"),
        ),
        "heroku" => tr(
            &format!("\nThen, with the Heroku CLI, once the files are committed:\n  heroku create --stack container\n{addon}  heroku config:set APP_KEY=\"$(openssl rand -base64 48)\"\n  git push heroku main\n"),
            &format!("\nEnsuite, avec la CLI de Heroku, une fois les fichiers commités :\n  heroku create --stack container\n{addon}  heroku config:set APP_KEY=\"$(openssl rand -base64 48)\"\n  git push heroku main\n"),
        ),
        _ => tr(
            "\nThen, in the repository on GitHub, Settings → Secrets and variables → Actions:\n  the secret HEROKU_API_KEY (Heroku: Account settings, API Key) and the variable HEROKU_APP_NAME.\nEach push is then checked and tested; the green branches are merged into main and deployed.\n",
            "\nEnsuite, dans le dépôt sur GitHub, Settings → Secrets and variables → Actions :\n  le secret HEROKU_API_KEY (Heroku : Account settings, API Key) et la variable HEROKU_APP_NAME.\nChaque push est alors vérifié et testé ; les branches vertes sont fusionnées dans main et déployées.\n",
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
}
