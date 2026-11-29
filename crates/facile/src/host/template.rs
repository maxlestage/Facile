//! `template(name data)`: a file of the application's `templates/` folder,
//! rendered with the values given. See [`crate::templates`].

use facile_core::host;
use facile_core::util::{self, error, text_arg, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::Value;

fn template(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let name = text_arg(a, 0, "template", span)?;
    let data = match a.get(1) {
        None | Some(Value::Unit) => Value::Unit,
        Some(v @ (Value::Record(_) | Value::Dict(_))) => v.clone(),
        Some(v) => {
            return Err(error(
                "template",
                tr(
                    &format!("the values of a template are a record: `template(\"{name}\" {{title: \"Home\"}})`, not {}", util::short(v)),
                    &format!(
                        "les valeurs d'un modèle sont un enregistrement : `template(\"{name}\" {{title: \"Accueil\"}})`, pas {}",
                        util::short(v)
                    ),
                ),
                span,
            ))
        }
    };
    let html = crate::templates::render(name, &data).map_err(|e| error("template", e, span))?;
    Ok(util::record(vec![("raw", Value::text(&html))]))
}

pub static TEMPLATE: &[Builtin] = &[host!("template", "template(name values)", 1, 2, template,
    "A file of the folder `templates/` of the application, rendered with minijinja (Jinja's language: `{{ title }}`, `{% for %}`, `{% if %}`, filters, `{% extends \"base.html\" %}` and `{% block %}`, `{% include %}`, macros), given a record of values: `template(\"tasks.html\" {title: \"Tasks\" tasks: db.all(tasks)})`. Values are escaped in `.html`, `.htm` and `.xml` files (`|safe` for HTML you trust; a view given is written as HTML). The result is a view: a handler returns it as HTML, a page holds it. The files are read when the application loads, and a mistake stops it with the file and the line; `facile dev` reloads them when they change.",
    "Un fichier du dossier `templates/` de l'application, rendu avec minijinja (le langage de Jinja : `{{ title }}`, `{% for %}`, `{% if %}`, des filtres, `{% extends \"base.html\" %}` et `{% block %}`, `{% include %}`, des macros), avec un enregistrement de valeurs : `template(\"taches.html\" {title: \"Tâches\" taches: db.all(taches)})`. Les valeurs sont échappées dans les fichiers `.html`, `.htm` et `.xml` (`|safe` pour du HTML de confiance ; une vue donnée est écrite en HTML). Le résultat est une vue : un handler la renvoie en HTML, une page la contient. Les fichiers sont lus au chargement de l'application, et une erreur l'arrête avec le fichier et la ligne ; `facile dev` les recharge quand ils changent.")];
