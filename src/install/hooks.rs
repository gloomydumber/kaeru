//! Agents' hook files, such as Claude Code's `settings.json`, Codex's
//! `hooks.json` and Copilot CLI's `hooks/kaeru.json`: adding kaeru's
//! `SessionStart` hook, and taking it out again, without touching anything
//! else in the file, not even the order of its keys. Most of them have the
//! same shape, [`Shape::Groups`]:
//! `{"hooks": {"SessionStart": [{"hooks": [{"type": "command", ...}]}]}}`.
//! Codex shows a hook's `statusMessage` as its name when it asks you to trust
//! the hook, so kaeru's Codex hook has one. Antigravity's `hooks.json` has
//! another, [`Shape::Named`], with sets of hooks under names of their own:
//! `{"<name>": {"SessionStart": [{"type": "command", ...}]}}`. pi and Oh My
//! Pi run no hook commands, so kaeru gives them an extension of its own
//! instead, [`Shape::Extension`].

use anyhow::{Context, Result};
use serde_json::{Value, json};

/// How an agent's hook file holds its hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// In groups, under `hooks` and the name of the event, as Claude Code's
    /// `settings.json` holds them.
    Groups,
    /// In sets of hooks, each under a name of its own, as Antigravity's
    /// `hooks.json` holds them. kaeru's hook goes in the set with this name.
    Named(&'static str),
    /// Not as JSON: the file is an extension of kaeru's own, with this
    /// source, which the agent loads from its `extensions` folder, as pi
    /// and Oh My Pi do.
    Extension(&'static str),
}

/// Returns whether the file's JSON runs `command` from a `SessionStart` hook.
pub fn has_hook(root: &Value, command: &str) -> bool {
    root.pointer("/hooks/SessionStart")
        .and_then(Value::as_array)
        .is_some_and(|groups| groups.iter().any(|group| runs(group, command)))
}

/// Returns where the `SessionStart` hook that runs `command` is: the place
/// of its group, and its place in the group.
pub fn place_of(root: &Value, command: &str) -> Option<(usize, usize)> {
    let groups = root.pointer("/hooks/SessionStart")?.as_array()?;
    groups.iter().enumerate().find_map(|(group, value)| {
        let hooks = value.get("hooks")?.as_array()?;
        let index = hooks.iter().position(|hook| is(hook, command))?;
        Some((group, index))
    })
}

/// Returns whether a group of hooks runs `command`.
fn runs(group: &Value, command: &str) -> bool {
    group
        .get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|hooks| hooks.iter().any(|hook| is(hook, command)))
}

/// Returns whether a hook is the command hook that runs `command`.
fn is(hook: &Value, command: &str) -> bool {
    hook.get("command").and_then(Value::as_str) == Some(command)
}

/// Adds a `SessionStart` hook that runs `command`, unless the JSON has one,
/// with `name` as its `statusMessage` when there is one. Returns whether it
/// changed anything.
///
/// # Errors
///
/// Fails when the JSON, its `hooks` or its `SessionStart` has another shape,
/// which kaeru leaves alone.
pub fn add_hook(root: &mut Value, command: &str, name: Option<&str>) -> Result<bool> {
    if has_hook(root, command) {
        return Ok(false);
    }
    let file = root
        .as_object_mut()
        .context("the file isn't a JSON object")?;
    let hooks = file
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("its \"hooks\" isn't an object")?;
    let start = hooks
        .entry("SessionStart")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .context("its \"hooks.SessionStart\" isn't a list")?;
    let mut hook = json!({ "type": "command", "command": command });
    if let Some(name) = name {
        hook["statusMessage"] = json!(name);
    }
    start.push(json!({ "hooks": [hook] }));
    Ok(true)
}

/// Takes every `SessionStart` hook that runs `command` out of the JSON, along
/// with the lists and objects that this leaves empty. Returns whether it
/// changed anything.
pub fn remove_hook(root: &mut Value, command: &str) -> bool {
    let before = root.clone();
    if let Some(start) = root
        .pointer_mut("/hooks/SessionStart")
        .and_then(Value::as_array_mut)
    {
        for group in start.iter_mut() {
            if let Some(hooks) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                hooks.retain(|hook| !is(hook, command));
            }
        }
        start.retain(|group| {
            group
                .get("hooks")
                .and_then(Value::as_array)
                .is_none_or(|hooks| !hooks.is_empty())
        });
    }
    if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        if hooks
            .get("SessionStart")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            hooks.shift_remove("SessionStart");
        }
        if hooks.is_empty()
            && let Some(file) = root.as_object_mut()
        {
            file.shift_remove("hooks");
        }
    }
    *root != before
}

/// Returns whether a file of named sets of hooks runs `command` from a
/// `SessionStart` hook, in any of its sets.
pub fn has_named_hook(root: &Value, command: &str) -> bool {
    root.as_object().is_some_and(|sets| {
        sets.values().any(|set| {
            set.get("SessionStart")
                .and_then(Value::as_array)
                .is_some_and(|hooks| hooks.iter().any(|hook| is(hook, command)))
        })
    })
}

/// Adds a `SessionStart` hook that runs `command` to the set called `name`
/// in a file of named sets of hooks, unless one of its sets has one. Returns
/// whether it changed anything.
///
/// # Errors
///
/// Fails when the JSON, the set or its `SessionStart` has another shape,
/// which kaeru leaves alone.
pub fn add_named_hook(root: &mut Value, command: &str, name: &str) -> Result<bool> {
    if has_named_hook(root, command) {
        return Ok(false);
    }
    let set = root
        .as_object_mut()
        .context("the file isn't a JSON object")?
        .entry(name)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .with_context(|| format!("its {name:?} isn't an object"))?;
    set.entry("SessionStart")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .with_context(|| format!("its \"{name}.SessionStart\" isn't a list"))?
        .push(json!({ "type": "command", "command": command }));
    Ok(true)
}

/// Takes every `SessionStart` hook that runs `command` out of a file of
/// named sets of hooks, along with the lists that this leaves empty, and the
/// sets that it leaves with nothing but whether they are on. Returns whether
/// it changed anything.
pub fn remove_named_hook(root: &mut Value, command: &str) -> bool {
    let Some(sets) = root.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    let mut emptied = Vec::new();
    for (name, set) in sets.iter_mut() {
        let Some(set) = set.as_object_mut() else {
            continue;
        };
        let Some(start) = set.get_mut("SessionStart").and_then(Value::as_array_mut) else {
            continue;
        };
        let count = start.len();
        start.retain(|hook| !is(hook, command));
        if start.len() == count {
            continue;
        }
        changed = true;
        if start.is_empty() {
            set.shift_remove("SessionStart");
            if set.keys().all(|key| key == "enabled") {
                emptied.push(name.clone());
            }
        }
    }
    for name in emptied {
        sets.shift_remove(&name);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMAND: &str = "kaeru hook claude";

    #[test]
    fn the_hook_is_added_and_everything_else_is_kept() {
        let mut root = json!({
            "model": "some-model",
            "hooks": {
                "SessionStart": [{ "hooks": [{ "type": "command", "command": "other" }] }],
                "Stop": [{ "hooks": [{ "type": "command", "command": "notify" }] }]
            }
        });
        assert!(add_hook(&mut root, COMMAND, None).unwrap());
        assert!(has_hook(&root, COMMAND));
        assert!(has_hook(&root, "other"));
        assert_eq!(root["model"], "some-model");
        assert_eq!(root["hooks"]["Stop"][0]["hooks"][0]["command"], "notify");
    }

    #[test]
    fn adding_twice_changes_nothing() {
        let mut root = json!({});
        assert!(add_hook(&mut root, COMMAND, None).unwrap());
        let once = root.clone();
        assert!(!add_hook(&mut root, COMMAND, None).unwrap());
        assert_eq!(root, once);
    }

    #[test]
    fn a_hook_can_have_a_name() {
        let mut root = json!({});
        add_hook(&mut root, "kaeru hook codex", Some("kaeru: test")).unwrap();
        assert_eq!(
            root,
            json!({ "hooks": { "SessionStart": [{ "hooks": [{
                "type": "command",
                "command": "kaeru hook codex",
                "statusMessage": "kaeru: test"
            }] }] } })
        );
        assert!(remove_hook(&mut root, "kaeru hook codex"));
        assert_eq!(root, json!({}));
    }

    #[test]
    fn removing_leaves_the_file_as_it_was() {
        let original = json!({
            "model": "some-model",
            "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "notify" }] }] }
        });
        let mut root = original.clone();
        add_hook(&mut root, COMMAND, None).unwrap();
        assert!(remove_hook(&mut root, COMMAND));
        assert_eq!(root, original);
        assert!(!remove_hook(&mut root, COMMAND));
    }

    #[test]
    fn removing_from_a_file_with_only_kaeru_s_hook_empties_it() {
        let mut root = json!({});
        add_hook(&mut root, COMMAND, None).unwrap();
        remove_hook(&mut root, COMMAND);
        assert_eq!(root, json!({}));
    }

    #[test]
    fn a_file_of_another_shape_is_left_alone() {
        let mut root = json!({ "hooks": "not an object" });
        assert!(add_hook(&mut root, COMMAND, None).is_err());
        assert_eq!(root, json!({ "hooks": "not an object" }));
        assert!(add_hook(&mut json!([1, 2]), COMMAND, None).is_err());
    }

    #[test]
    fn the_key_order_of_the_file_is_kept() {
        let mut root: Value = serde_json::from_str(r#"{"zeta":1,"alpha":2}"#).unwrap();
        add_hook(&mut root, COMMAND, None).unwrap();
        let text = serde_json::to_string(&root).unwrap();
        assert!(text.starts_with(r#"{"zeta":1,"alpha":2,"hooks""#));
    }

    #[test]
    fn taking_the_hook_out_keeps_the_order_of_the_other_keys() {
        let kaeru = format!(r#"[{{"hooks":[{{"type":"command","command":"{COMMAND}"}}]}}]"#);
        let events = format!(r#"{{"SessionStart":{kaeru},"Stop":[],"Notification":[]}}"#);
        let mut root: Value =
            serde_json::from_str(&format!(r#"{{"zeta":1,"hooks":{events},"alpha":2}}"#)).unwrap();
        assert!(remove_hook(&mut root, COMMAND));
        assert_eq!(
            serde_json::to_string(&root).unwrap(),
            r#"{"zeta":1,"hooks":{"Stop":[],"Notification":[]},"alpha":2}"#
        );
        let only =
            format!(r#"{{"zeta":1,"hooks":{{"SessionStart":{kaeru}}},"alpha":2,"omega":3}}"#);
        let mut root: Value = serde_json::from_str(&only).unwrap();
        assert!(remove_hook(&mut root, COMMAND));
        assert_eq!(
            serde_json::to_string(&root).unwrap(),
            r#"{"zeta":1,"alpha":2,"omega":3}"#
        );
    }

    const NAMED: &str = "kaeru hook antigravity";

    #[test]
    fn a_named_hook_goes_in_a_set_of_its_own_and_comes_out_with_it() {
        let text = r#"{"$schema":"x","notify":{"Stop":[{"type":"command","command":"notify"}]}}"#;
        let mut root: Value = serde_json::from_str(text).unwrap();
        assert!(!has_named_hook(&root, NAMED));
        assert!(add_named_hook(&mut root, NAMED, "kaeru").unwrap());
        assert!(has_named_hook(&root, NAMED));
        assert_eq!(
            root["kaeru"],
            json!({ "SessionStart": [{ "type": "command", "command": NAMED }] })
        );
        let once = root.clone();
        assert!(!add_named_hook(&mut root, NAMED, "kaeru").unwrap());
        assert_eq!(root, once);
        assert!(remove_named_hook(&mut root, NAMED));
        assert_eq!(serde_json::to_string(&root).unwrap(), text);
        assert!(!remove_named_hook(&mut root, NAMED));
    }

    #[test]
    fn a_named_hook_is_found_and_taken_out_of_any_set() {
        let text = format!(
            r#"{{"mine":{{"enabled":false,"SessionStart":[{{"type":"command","command":"{NAMED}"}},
                {{"type":"command","command":"other"}}]}},
              "kaeru":{{"enabled":false,"SessionStart":[{{"command":"{NAMED}"}}]}},
              "empty":{{}},"last":{{"Stop":[]}}}}"#
        );
        let mut root: Value = serde_json::from_str(&text).unwrap();
        assert!(has_named_hook(&root, NAMED));
        assert!(!add_named_hook(&mut root, NAMED, "kaeru").unwrap());
        assert!(remove_named_hook(&mut root, NAMED));
        assert_eq!(
            serde_json::to_string(&root).unwrap(),
            r#"{"mine":{"enabled":false,"SessionStart":[{"type":"command","command":"other"}]},"empty":{},"last":{"Stop":[]}}"#
        );
    }

    #[test]
    fn a_file_of_named_sets_of_another_shape_is_left_alone() {
        let mut root = json!({ "kaeru": "not an object" });
        assert!(add_named_hook(&mut root, NAMED, "kaeru").is_err());
        let mut root = json!({ "kaeru": { "SessionStart": {} } });
        assert!(add_named_hook(&mut root, NAMED, "kaeru").is_err());
        assert!(add_named_hook(&mut json!([1, 2]), NAMED, "kaeru").is_err());
    }
}
