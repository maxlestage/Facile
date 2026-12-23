//! The commands of the database: `facile db:migrate`, `facile db:status`,
//! `facile db:seed`, and `facile nuage create` / `facile nuage list` for the
//! applications of a Nuage DB server.

use std::path::Path;

use facile::migrations::Status;
use facile::orm::nuage::server::Admin;
use facile::runtime::Runtime;

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

/// `1 migration`, `6 migrations`.
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What a command of the database does once the application is loaded.
#[derive(Clone, Copy, PartialEq)]
pub enum Db {
    Migrate,
    Status,
    Seed,
}

/// One line per migration: its version, its name, whether it ran.
fn table(status: &[Status]) -> String {
    let width = status.iter().map(|s| s.name.chars().count()).max().unwrap_or(0);
    let digits = status.iter().map(|s| s.version.to_string().len()).max().unwrap_or(1);
    let mut out = String::new();
    for s in status {
        let state = match &s.applied_at {
            Some(at) => format!("{} {at}", tr("applied", "passée")),
            None => tr("pending", "en attente"),
        };
        let pad = " ".repeat(width.saturating_sub(s.name.chars().count()));
        out.push_str(&format!("  {:>digits$}  {}{pad}  {state}\n", s.version, s.name));
    }
    out
}

/// Runs a command of the database on the loaded application, and gives what to print.
pub fn database(rt: &mut Runtime, what: Db) -> Result<String, String> {
    let mut out = format!("{}: {}\n", tr("database", "base de données"), rt.database_name());
    rt.start(false)?;
    match what {
        Db::Status => {
            let status = rt.migration_status()?;
            if status.is_empty() {
                out.push_str(&tr(
                    "no migrations: give some to `migrations(app [migration(1 \"name\" ...)])`\n",
                    "pas de migrations : donnez-en à `migrations(app [migration(1 \"nom\" ...)])`\n",
                ));
            }
            out.push_str(&table(&status));
        }
        Db::Migrate => {
            let ran = rt.migrate()?;
            for s in &ran {
                out.push_str(&format!("✓ {} {}\n", s.version, s.name));
            }
            let all = rt.migration_status()?.len();
            out.push_str(&match (all, ran.len()) {
                (0, _) => tr(
                    "no migrations to run (`migrations(app [...])` gives some); the tables of the models are up to date\n",
                    "pas de migrations à exécuter (`migrations(app [...])` en donne) ; les tables des modèles sont à jour\n",
                ),
                (all, 0) => tr(
                    &format!("nothing to migrate: the {} have run\n", count(all, "migration", "migrations")),
                    &format!("rien à migrer : {} déjà passée(s)\n", count(all, "migration", "migrations")),
                ),
                (_, n) => tr(
                    &format!("{} ran\n", count(n, "migration", "migrations")),
                    &format!("{} exécutée(s)\n", count(n, "migration", "migrations")),
                ),
            });
        }
        Db::Seed => {
            // The seeds fill the tables as the application has them now.
            rt.migrate()?;
            let n = rt.seed()?;
            out.push_str(&match n {
                0 => tr(
                    "no seed to run: give a function to `seed(app function)`\n",
                    "pas de fonction `seed` à exécuter : donnez-en une à `seed(app fonction)`\n",
                ),
                n => tr(
                    &format!("{} ran\n", count(n, "seed", "seeds")),
                    &format!("{} exécutée(s)\n", count(n, "fonction `seed`", "fonctions `seed`")),
                ),
            });
        }
    }
    Ok(out)
}

// ----- facile nuage -------------------------------------------------------

pub fn nuage_usage() -> String {
    tr(
        "  facile nuage create [NAME] [DESCRIPTION]
                           a new application on the Nuage DB server (NUAGE_URL,
                           NUAGE_ADMIN_TOKEN): its NUAGE_URL and NUAGE_TOKEN go in .env;
                           the name is the folder's by default; --print shows them instead
  facile nuage list        the applications of the server",
        "  facile nuage create [NOM] [DESCRIPTION]
                           une nouvelle application sur le serveur Nuage DB (NUAGE_URL,
                           NUAGE_ADMIN_TOKEN) : ses NUAGE_URL et NUAGE_TOKEN vont dans .env ;
                           le nom est celui du dossier par défaut ; --print les affiche à la place
  facile nuage list        les applications du serveur",
    )
}

/// `.env` with `KEY=value` set for each pair: an existing line of the key is
/// replaced (the first; later ones are removed), a new key is added at the end.
pub fn env_with(text: &str, pairs: &[(&str, &str)]) -> String {
    let mut done = vec![false; pairs.len()];
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let key = trimmed.strip_prefix("export ").unwrap_or(trimmed).split('=').next().unwrap_or_default().trim();
        match pairs.iter().position(|(k, _)| *k == key) {
            Some(i) if !done[i] => {
                out.push(format!("{}={}", pairs[i].0, pairs[i].1));
                done[i] = true;
            }
            Some(_) => {}
            None => out.push(line.to_owned()),
        }
    }
    for (i, (k, v)) in pairs.iter().enumerate() {
        if !done[i] {
            out.push(format!("{k}={v}"));
        }
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// The name of an application on a Nuage DB server, from a folder's name:
/// lowercase letters, digits, `-` and `_`, 63 at most.
pub fn app_name(folder: &str) -> String {
    let name: String =
        folder.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    name.trim_matches('-').chars().take(63).collect()
}

/// `.gitignore` lists `.env`, or gets it: its token must not be committed.
fn ignore_env(root: &Path) -> Result<bool, String> {
    let path = root.join(".gitignore");
    if !path.exists() && !root.join(".git").exists() {
        return Ok(false);
    }
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    if text.lines().any(|l| matches!(l.trim(), ".env" | "/.env" | ".env*" | "*.env")) {
        return Ok(false);
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(".env\n");
    std::fs::write(&path, text).map_err(|e| format!(".gitignore: {e}"))?;
    Ok(true)
}

/// `facile nuage create [NAME] [DESCRIPTION] [--print]` and `facile nuage list`, in the folder `root`.
/// `admin_token` is the management token as the environment gave it (never the `.env` file).
pub fn nuage(root: &Path, args: &[String], print: bool, admin_token: Option<String>) -> Result<(), String> {
    let admin = || -> Result<(Admin, String), String> {
        let var = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let url = var("NUAGE_URL").ok_or_else(|| {
            tr(
                "set NUAGE_URL to your Nuage DB server (https://...), in the environment or in .env",
                "mettez dans NUAGE_URL l'adresse de votre serveur Nuage DB (https://...), dans l'environnement ou dans .env",
            )
        })?;
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(tr(
                &format!("NUAGE_URL={url} is a folder (Nuage DB in the project): `facile nuage` needs a server, https://..."),
                &format!("NUAGE_URL={url} est un dossier (Nuage DB dans le projet) : `facile nuage` a besoin d'un serveur, https://..."),
            ));
        }
        let token = admin_token.clone().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).ok_or_else(|| {
            tr(
                "set NUAGE_ADMIN_TOKEN, the server's management token, in the environment (not in .env: it opens every application of the server). On the server's computer, `sudo nuage apps create <name>` needs none",
                "mettez dans l'environnement NUAGE_ADMIN_TOKEN, le jeton de gestion du serveur (pas dans .env : il ouvre toutes les applications du serveur). Sur l'ordinateur du serveur, `sudo nuage apps create <nom>` n'en demande pas",
            )
        })?;
        Ok((Admin::new(&url, &token)?, url))
    };
    match args.split_first().map(|(c, rest)| (c.as_str(), rest)) {
        Some(("create", rest)) => {
            let name = match rest.first() {
                Some(name) => name.clone(),
                None => {
                    let folder =
                        root.canonicalize().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default();
                    let name = app_name(&folder);
                    if name.is_empty() {
                        return Err(tr("give a name: `facile nuage create shop`", "donnez un nom : `facile nuage create boutique`"));
                    }
                    name
                }
            };
            let description = rest.get(1..).map(|d| d.join(" ")).unwrap_or_default();
            let (mut admin, _) = admin()?;
            let made = admin.create(&name, &description)?;
            if print {
                println!("NUAGE_URL={}\nNUAGE_TOKEN={}", made.url, made.token);
                return Ok(());
            }
            let file = root.join(".env");
            let before = std::fs::read_to_string(&file).unwrap_or_default();
            std::fs::write(&file, env_with(&before, &[("NUAGE_URL", &made.url), ("NUAGE_TOKEN", &made.token)]))
                .map_err(|e| format!(".env: {e}"))?;
            println!(
                "{}",
                tr(
                    &format!("✓ application `{}` created on {}, with its own database", made.name, made.url),
                    &format!("✓ application `{}` créée sur {}, avec sa propre base", made.name, made.url),
                )
            );
            println!(
                "{}",
                tr(
                    "  .env: NUAGE_URL and NUAGE_TOKEN written: `facile dev` runs on it",
                    "  .env : NUAGE_URL et NUAGE_TOKEN écrits : `facile dev` tourne dessus"
                )
            );
            if ignore_env(root)? {
                println!(
                    "{}",
                    tr(
                        "  .gitignore: .env added (its token must not be committed)",
                        "  .gitignore : .env ajouté (son jeton ne doit pas être versionné)"
                    )
                );
            }
            println!(
                "{}",
                tr(
                    &format!(
                        "  production: set the same two variables on your host:\n  NUAGE_URL={}\n  NUAGE_TOKEN={}",
                        made.url, made.token
                    ),
                    &format!(
                        "  production : définissez les deux mêmes variables chez votre hébergeur :\n  NUAGE_URL={}\n  NUAGE_TOKEN={}",
                        made.url, made.token
                    ),
                )
            );
            Ok(())
        }
        Some(("list", [])) => {
            let (mut admin, _) = admin()?;
            for app in admin.list()? {
                let mut line =
                    format!("{}\t{}", app.name, count(app.tokens, tr("token", "jeton").as_str(), tr("tokens", "jetons").as_str()));
                if !app.description.is_empty() {
                    line.push_str(&format!("\t{}", app.description));
                }
                println!("{line}");
            }
            Ok(())
        }
        _ => Err(format!("{}\n{}", tr("usage:", "utilisation :"), nuage_usage())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_the_env_file_keeps_the_rest() {
        let before = "# my app\nAPP_KEY=k\nNUAGE_URL=http://old\nexport NUAGE_TOKEN=old\nNUAGE_URL=dup\n";
        let after = env_with(before, &[("NUAGE_URL", "https://db.example.com"), ("NUAGE_TOKEN", "nuage_x"), ("NUAGE_BRANCH", "preview")]);
        assert_eq!(after, "# my app\nAPP_KEY=k\nNUAGE_URL=https://db.example.com\nNUAGE_TOKEN=nuage_x\nNUAGE_BRANCH=preview\n");
        assert_eq!(env_with("", &[("A", "1")]), "A=1\n");
    }

    #[test]
    fn names_from_folders() {
        assert_eq!(app_name("my-app"), "my-app");
        assert_eq!(app_name("Mon App.ry"), "mon-app-ry");
        assert_eq!(app_name(&"a".repeat(80)).len(), 63);
        assert_eq!(app_name("---"), "");
    }

    #[test]
    fn the_table_of_migrations() {
        let status = [
            Status { version: 1, name: "tables".into(), applied_at: Some("2026-11-28T08:30:00Z".into()) },
            Status { version: 12, name: "a".into(), applied_at: None },
        ];
        assert_eq!(table(&status), "   1  tables  applied 2026-11-28T08:30:00Z\n  12  a       pending\n");
    }
}
