// A page as Aurora reads it: the browser's accessibility tree, cut down to what a person
// using a screen reader would hear, with a reference on everything she can act on.
//
// The reference is the element's backend node id, which the browser keeps for as long as
// the element exists. So `e512` in one snapshot still means the same button in the next one,
// and a click by reference needs no script on the page to find it again.

use std::collections::HashMap;

use serde_json::Value;

/// Roles Aurora can act on. Each gets a reference.
const ACTIONABLE: &[&str] = &[
    "button",
    "link",
    "textbox",
    "searchbox",
    "checkbox",
    "radio",
    "combobox",
    "listbox",
    "option",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "tab",
    "switch",
    "slider",
    "spinbutton",
    "treeitem",
];

/// Roles that only hold other things and say nothing themselves.
const SILENT: &[&str] = &[
    "generic",
    "none",
    "presentation",
    "LineBreak",
    "InlineTextBox",
    "LayoutTable",
    "LayoutTableRow",
    "LayoutTableCell",
];

/// States worth saying, by the protocol's property name.
const STATES: &[&str] = &[
    "checked", "expanded", "disabled", "focused", "required", "selected",
];

fn text_of(node: &Value, key: &str) -> String {
    match node.get(key).and_then(|v| v.get("value")) {
        Some(Value::String(text)) => text.split_whitespace().collect::<Vec<_>>().join(" "),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn states(node: &Value) -> Vec<String> {
    node.get("properties")
        .and_then(Value::as_array)
        .map(|properties| {
            properties
                .iter()
                .filter_map(|property| {
                    let name = property.get("name")?.as_str()?;
                    if !STATES.contains(&name) {
                        return None;
                    }
                    match property.get("value")?.get("value")? {
                        Value::Bool(true) => Some(name.to_string()),
                        Value::String(value) if value != "false" => Some(format!("{name}={value}")),
                        _ => None,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The reference Aurora uses for an element: `e` and its backend node id.
pub fn reference(backend_node_id: i64) -> String {
    format!("e{backend_node_id}")
}

/// The backend node id a reference names, if it is one.
pub fn backend_node(reference: &str) -> Option<i64> {
    reference
        .trim()
        .strip_prefix('e')
        .and_then(|digits| digits.parse().ok())
        .filter(|id: &i64| *id > 0)
}

/// Renders `Accessibility.getFullAXTree`'s nodes as indented lines, at most `limit` bytes.
pub fn render(nodes: &[Value], limit: usize) -> String {
    let by_id: HashMap<&str, &Value> = nodes
        .iter()
        .filter_map(|node| Some((node.get("nodeId")?.as_str()?, node)))
        .collect();
    let Some(root) = nodes
        .iter()
        .find(|node| node.get("parentId").is_none())
        .or_else(|| nodes.first())
    else {
        return String::new();
    };

    let mut out = String::new();
    let mut stack = vec![(root, 0usize)];
    let mut truncated = false;
    while let Some((node, depth)) = stack.pop() {
        if out.len() > limit {
            truncated = true;
            break;
        }
        let role = text_of(node, "role");
        let name = text_of(node, "name");
        let ignored = node
            .get("ignored")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let actionable = ACTIONABLE.contains(&role.as_str());
        let shown =
            !ignored && !SILENT.contains(&role.as_str()) && (actionable || !name.is_empty());
        let mut child_depth = depth;
        if shown {
            let mut line = format!("{}{}", "  ".repeat(depth), friendly_role(&role));
            if actionable {
                if let Some(id) = node.get("backendDOMNodeId").and_then(Value::as_i64) {
                    line.push_str(&format!(" [{}]", reference(id)));
                }
            }
            if !name.is_empty() {
                line.push_str(&format!(" {name:?}"));
            }
            let value = text_of(node, "value");
            if !value.is_empty() && value != name {
                line.push_str(&format!(" value={value:?}"));
            }
            for state in states(node) {
                line.push_str(&format!(" ({state})"));
            }
            out.push_str(&line);
            out.push('\n');
            child_depth = depth + 1;
        }
        // The text under a StaticText is its own name again, split into runs.
        if role == "StaticText" {
            continue;
        }
        let children: Vec<&Value> = node
            .get("childIds")
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| by_id.get(id.as_str()?).copied())
                    .collect()
            })
            .unwrap_or_default();
        for child in children.into_iter().rev() {
            stack.push((child, child_depth));
        }
    }
    if truncated {
        out.push_str("…[the rest of the page was cut; scroll and look again to read more]\n");
    }
    out
}

fn friendly_role(role: &str) -> &str {
    match role {
        "RootWebArea" => "page",
        "StaticText" => "text",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: &str, parent: Option<&str>, role: &str, name: &str, children: &[&str]) -> Value {
        let mut node = json!({
            "nodeId": id,
            "ignored": false,
            "role": {"type": "role", "value": role},
            "name": {"type": "computedString", "value": name},
            "childIds": children,
            "backendDOMNodeId": id.parse::<i64>().unwrap() * 10,
        });
        if let Some(parent) = parent {
            node["parentId"] = json!(parent);
        }
        node
    }

    #[test]
    fn actionable_things_carry_a_reference_and_containers_say_nothing() {
        let mut search = node("4", Some("2"), "textbox", "Search mail", &[]);
        search["value"] = json!({"type": "string", "value": "invoices"});
        search["properties"] =
            json!([{"name": "focused", "value": {"type": "booleanOrUndefined", "value": true}}]);
        let nodes = vec![
            node("1", None, "RootWebArea", "Inbox", &["2"]),
            node("2", Some("1"), "generic", "", &["3", "4", "5"]),
            node("3", Some("2"), "heading", "Inbox", &[]),
            search,
            node("5", Some("2"), "StaticText", "3 unread", &["6"]),
            node("6", Some("5"), "InlineTextBox", "3 unread", &[]),
        ];
        let text = render(&nodes, 10_000);
        assert_eq!(
            text,
            "page \"Inbox\"\n  heading \"Inbox\"\n  textbox [e40] \"Search mail\" value=\"invoices\" (focused)\n  text \"3 unread\"\n"
        );
    }

    #[test]
    fn an_ignored_node_is_not_shown_but_its_children_are() {
        let mut hidden = node("2", Some("1"), "group", "wrapper", &["3"]);
        hidden["ignored"] = json!(true);
        let nodes = vec![
            node("1", None, "RootWebArea", "", &["2"]),
            hidden,
            node("3", Some("2"), "button", "Send", &[]),
        ];
        assert_eq!(render(&nodes, 10_000), "button [e30] \"Send\"\n");
    }

    #[test]
    fn a_long_page_is_cut_and_says_so() {
        let mut nodes = vec![node("1", None, "RootWebArea", "", &[])];
        let ids: Vec<String> = (2..400).map(|n| n.to_string()).collect();
        nodes[0]["childIds"] = json!(ids);
        for id in &ids {
            nodes.push(node(
                id,
                Some("1"),
                "link",
                "a link with a fairly long name",
                &[],
            ));
        }
        let text = render(&nodes, 500);
        assert!(text.len() < 700, "{}", text.len());
        assert!(text.ends_with("look again to read more]\n"));
    }

    #[test]
    fn references_go_both_ways_and_nonsense_is_refused() {
        assert_eq!(backend_node(&reference(512)), Some(512));
        assert_eq!(backend_node(" e7 "), Some(7));
        assert_eq!(backend_node("512"), None);
        assert_eq!(backend_node("e-1"), None);
        assert_eq!(backend_node("e0"), None);
    }
}
