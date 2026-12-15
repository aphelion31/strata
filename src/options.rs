//! Purpose: Shared form renderer for rclone backend options: the fields of a remote type
//!          (New/Edit remote, New mount, New serve), as OptionField and OptionGroupCard
//!          render them in the original React UI.
//! Caller: remotes (New/Edit), mounts (New), serves (New).
//! Dependencies: web (App, for config/providers), askama, serde_json.
//! Main functions: backends, sections, form_html, group_html, values_from, parameters.
//! Side effects: Calls config/providers. Renders no state; the caller decides what to store.
//!
//! Form field names are `opt.<rclone option name>`, so option names never clash with the
//! page's own fields (name, type, ...). Ids are `<prefix>opt-<n>`: pass a unique prefix per form
//! when one page renders two forms.

use crate::web::App;
use askama::Template;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Prefix of every option field name on a form.
pub const PREFIX: &str = "opt.";

/// Backends the original hides from every list of types.
const HIDDEN_BACKENDS: &[&str] = &["uptobox", "tardigrade"];

/// One option of a backend, as config/providers lists it.
#[derive(Clone, Debug, Default)]
pub struct OptionDef {
    pub name: String,
    pub help: String,
    pub kind: String,
    pub password: bool,
    pub required: bool,
    pub hidden: bool,
    pub advanced: bool,
    pub default: String,
    /// `(value, help)` pairs offered as suggestions.
    pub examples: Vec<(String, String)>,
    /// Providers this option belongs to, rclone's own comma list (`!` negates).
    pub provider: String,
}

/// A backend type (drive, s3, ...) with its options.
#[derive(Clone, Debug)]
pub struct Backend {
    pub name: String,
    pub description: String,
    pub options: Vec<OptionDef>,
}

/// One rendered field.
#[derive(Clone, Debug)]
pub struct Field {
    pub id: String,
    pub name: String,
    pub title: String,
    pub placeholder: String,
    pub description: String,
    pub is_bool: bool,
    pub password: bool,
    pub required: bool,
    pub value: String,
    pub checked: bool,
    pub examples: Vec<(String, String)>,
    pub list_id: String,
    /// The provider field: changing it re-renders the form (its option set depends on it).
    pub refresh: bool,
}

/// Where a form re-renders itself when a provider changes: GET `url`, swapped into `target`,
/// sending the whole form (hx-include closest form).
#[derive(Clone, Debug)]
pub struct Refresh {
    pub url: String,
    pub target: String,
}

/// The fields of a form: the default ones, and the ones behind "More options".
#[derive(Clone, Debug, Default)]
pub struct Sections {
    pub basic: Vec<Field>,
    pub advanced: Vec<Field>,
}

/// Loads every backend type, without the hidden ones, sorted by name.
pub async fn backends(app: &App) -> Result<Vec<Backend>, String> {
    let res = app
        .rc
        .call("config/providers", json!({}))
        .await
        .map_err(|e| e.0)?;
    let mut list: Vec<Backend> = res["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(parse_backend)
        .filter(|b| !HIDDEN_BACKENDS.contains(&b.name.as_str()))
        .collect();
    list.sort_by_key(|b| b.name.to_lowercase());
    Ok(list)
}

/// The backend called `name`, if any.
pub fn find<'a>(list: &'a [Backend], name: &str) -> Option<&'a Backend> {
    list.iter().find(|b| b.name == name)
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_string()
}

fn parse_backend(v: &Value) -> Backend {
    Backend {
        name: text(v, "Name"),
        description: text(v, "Description"),
        options: v["Options"]
            .as_array()
            .into_iter()
            .flatten()
            .map(parse_option)
            .collect(),
    }
}

/// The options listed under `info[key]` of an `options/info` answer (for example "mount",
/// "vfs", "filter", "main" or "serve"), in the same shape as config/providers options.
pub fn option_list(info: &Value, key: &str) -> Vec<OptionDef> {
    info[key]
        .as_array()
        .into_iter()
        .flatten()
        .map(parse_option)
        .collect()
}

/// One rclone option object, as config/providers and options/info list them.
pub fn parse_option(v: &Value) -> OptionDef {
    OptionDef {
        name: text(v, "Name"),
        help: text(v, "Help"),
        kind: text(v, "Type"),
        password: v["IsPassword"].as_bool().unwrap_or(false),
        required: v["Required"].as_bool().unwrap_or(false),
        hidden: v["Hide"].as_i64().unwrap_or(0) != 0,
        advanced: v["Advanced"].as_bool().unwrap_or(false),
        default: as_text(&v["DefaultStr"]),
        examples: v["Examples"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| (as_text(&e["Value"]), as_text(&e["Help"])))
            .collect(),
        provider: text(v, "Provider"),
    }
}

/// A config value as text: strings as they are, other JSON values as their JSON text.
pub fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Same truth words as the original: 1, true, yes, on (any case).
pub fn is_true(value: &str) -> bool {
    matches!(
        value.trim().to_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Options shown for this backend type and provider (the original's provider rules).
pub fn applies(o: &OptionDef, kind: &str, provider: &str) -> bool {
    if o.provider.is_empty() {
        return true;
    }
    if !provider.is_empty() && o.provider.contains(provider) && !o.provider.starts_with('!') {
        return true;
    }
    kind == "s3" && provider == "Other" && o.provider.contains('!')
}

/// The options a form shows, in order, split into the default and the "More options" part.
/// `values` holds the current value of each option by its rclone name; a missing one shows
/// the option's default. `prefix` keeps element ids unique when one page renders two forms.
/// `required_in_basic` keeps required advanced options in the default part (OptionGroupCard);
/// without it they sit behind "More options" (RemotesNew and RemotesEdit).
pub fn sections(
    options: &[OptionDef],
    kind: &str,
    provider: &str,
    values: &HashMap<String, String>,
    prefix: &str,
    required_in_basic: bool,
) -> Sections {
    let mut out = Sections::default();
    for (n, o) in options
        .iter()
        .filter(|o| !o.hidden && applies(o, kind, provider))
        .enumerate()
    {
        let advanced = o.advanced && !(required_in_basic && o.required);
        let field = field(o, values, provider, &format!("{prefix}opt-{n}"));
        if advanced {
            out.advanced.push(field);
        } else {
            out.basic.push(field);
        }
    }
    out
}

fn field(o: &OptionDef, values: &HashMap<String, String>, provider: &str, id: &str) -> Field {
    let raw = values
        .get(&o.name)
        .cloned()
        .unwrap_or_else(|| o.default.clone());
    // rclone's help: the first line is the hint, the rest the description.
    let (hint, rest) = match o.help.split_once('\n') {
        Some((first, rest)) => (first.to_string(), rest.to_string()),
        None => (o.help.clone(), String::new()),
    };
    let is_bool = o.kind == "bool";
    // The endpoint examples only make sense for a chosen provider, as in the original.
    let show_examples = o.name != "endpoint" || (!provider.is_empty() && provider != "Other");
    let examples = if !is_bool && show_examples {
        o.examples.clone()
    } else {
        Vec::new()
    };
    Field {
        list_id: format!("{id}-examples"),
        refresh: o.name == "provider",
        id: id.to_string(),
        name: format!("{PREFIX}{}", o.name),
        title: o.name.clone(),
        placeholder: if is_bool { String::new() } else { hint },
        description: rest,
        is_bool,
        password: o.password,
        required: o.required,
        checked: is_bool && is_true(&raw),
        value: if is_bool { String::new() } else { raw },
        examples,
    }
}

/// The values a form posted or a query carried, by rclone option name. An unchecked box sends
/// nothing, so a boolean option missing from `posted` is recorded as "false".
pub fn values_from(options: &[OptionDef], posted: &[(String, String)]) -> HashMap<String, String> {
    let mut values: HashMap<String, String> = posted
        .iter()
        .filter_map(|(k, v)| k.strip_prefix(PREFIX).map(|n| (n.to_string(), v.clone())))
        .collect();
    for o in options.iter().filter(|o| o.kind == "bool") {
        values
            .entry(o.name.clone())
            .or_insert_with(|| "false".to_string());
    }
    values
}

/// What to send to config/create (`all` false: only values that differ from the default) or
/// config/update (`all` true: every shown option). Booleans go as JSON booleans.
pub fn parameters(
    options: &[OptionDef],
    kind: &str,
    provider: &str,
    posted: &[(String, String)],
    all: bool,
) -> Map<String, Value> {
    let values = values_from(options, posted);
    let mut out = Map::new();
    for o in options
        .iter()
        .filter(|o| !o.hidden && applies(o, kind, provider))
    {
        let Some(raw) = values.get(&o.name) else {
            continue;
        };
        if o.kind == "bool" {
            let on = is_true(raw);
            if all || on != is_true(&o.default) {
                out.insert(o.name.clone(), Value::Bool(on));
            }
        } else if all || *raw != o.default {
            out.insert(o.name.clone(), Value::String(raw.clone()));
        }
    }
    out
}

#[derive(Template)]
#[template(path = "options_form.html")]
struct FormHtml<'a> {
    basic: &'a [Field],
    advanced: &'a [Field],
    refresh: Option<&'a Refresh>,
}

#[derive(Template)]
#[template(path = "options_group.html")]
struct GroupHtml<'a> {
    title: &'a str,
    description: &'a str,
    changed: usize,
    body: &'a str,
}

/// The fields of a form, with "More options" folding the advanced ones away. With `refresh`,
/// the provider field re-renders the form when it changes.
pub fn form_html(s: &Sections, refresh: Option<&Refresh>) -> String {
    render(FormHtml {
        basic: &s.basic,
        advanced: &s.advanced,
        refresh,
    })
}

/// A collapsible card around a form, with the count of changed options (OptionGroupCard).
/// `body` is `form_html` of the same sections.
pub fn group_html(title: &str, description: &str, changed: usize, body: &str) -> String {
    render(GroupHtml {
        title,
        description,
        changed,
        body,
    })
}

fn render(template: impl Template) -> String {
    template.render().unwrap_or_else(|error| {
        tracing::error!(%error, "option template rendering failed");
        String::new()
    })
}
