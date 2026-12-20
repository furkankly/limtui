//! The elements on a phone's screen, as Limrun's inspector reads them: an
//! iPhone's accessibility tree, or Android's view tree, asked for on the
//! signalling link.

use serde_json::{Value, json};

/// The most elements kept, as Limrun's own viewer keeps.
const MOST: usize = 500;

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub label: String,
    pub value: String,
    /// Its role or class: "Button", "android.widget.TextView".
    pub kind: String,
    pub id: String,
    pub enabled: bool,
    pub focused: bool,
    /// In the tree's units: points on an iPhone, pixels on Android.
    pub frame: Frame,
    /// What taps it in Limrun's SDK, as Limrun's viewer copies it.
    pub selector: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Frame {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    fn area(&self) -> f64 {
        self.width.max(0.0) * self.height.max(0.0)
    }

    fn same(&self, other: &Frame) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() < 0.5;
        near(self.x, other.x)
            && near(self.y, other.y)
            && near(self.width, other.width)
            && near(self.height, other.height)
    }
}

/// One reading of the screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    /// The screen's size in the tree's units.
    pub screen: (f64, f64),
    pub elements: Vec<Element>,
    /// What an element's id is called here: AXUniqueId, or resourceId.
    pub id_name: &'static str,
}

impl Tree {
    /// The smallest element under a point, in the tree's units.
    pub fn at(&self, x: f64, y: f64) -> Option<usize> {
        self.elements
            .iter()
            .enumerate()
            .filter(|(_, e)| e.frame.contains(x, y))
            .min_by(|a, b| a.1.frame.area().total_cmp(&b.1.frame.area()))
            .map(|(i, _)| i)
    }
}

/// What to send for a reading; `n` tells the answers apart.
pub fn ask(iphone: bool, n: u64) -> Value {
    let id = format!("limtui-tree-{n}");
    if iphone {
        json!({ "type": "elementTree", "id": id })
    } else {
        json!({ "type": "getElementTree", "id": id })
    }
}

/// The reading in an answer, or why there is none. None: not an answer.
pub fn answer(message: &Value) -> Option<Result<Tree, String>> {
    match message["type"].as_str()? {
        "elementTreeResult" => {
            if let Some(error) = message["error"].as_str() {
                return Some(Err(error.to_owned()));
            }
            let json = message["json"].as_str().unwrap_or("");
            Some(
                serde_json::from_str(json)
                    .map(|v: Value| iphone(&v))
                    .map_err(|e| format!("could not read the tree: {e}")),
            )
        }
        "getElementTreeResult" => {
            if let Some(error) = message.get("error").filter(|e| e.is_object()) {
                let said = error["message"].as_str().unwrap_or("getElementTree failed");
                return Some(Err(said.to_owned()));
            }
            let nodes = message["payload"]["nodes"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            Some(Ok(android(&nodes)))
        }
        _ => None,
    }
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_owned()
}

/// A string as JavaScript writes it.
fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

/// What taps an iPhone's element in Limrun's SDK: by its id, else by its
/// label and type.
fn iphone_selector(node: &Value) -> Option<String> {
    let (id, label, kind) = (
        text(node, "AXUniqueId"),
        text(node, "AXLabel"),
        text(node, "type"),
    );
    if !id.is_empty() {
        return Some(format!(
            "client.tapElement({{ AXUniqueId: {} }})",
            quoted(&id)
        ));
    }
    if label.is_empty() {
        return None;
    }
    let kind = if kind.is_empty() {
        String::new()
    } else {
        format!(", type: {}", quoted(&kind))
    };
    Some(format!(
        "client.tapElement({{ AXLabel: {}{kind} }})",
        quoted(&label)
    ))
}

/// An Android element's: by its resource id, else its description, else its text.
fn android_selector(node: &Value) -> Option<String> {
    ["resourceId", "contentDesc", "text"]
        .iter()
        .find_map(|key| {
            let value = text(node, key);
            (!value.is_empty()).then(|| {
                format!(
                    "client.tap({{ selector: {{ {key}: {} }} }})",
                    quoted(&value)
                )
            })
        })
}

fn iphone(tree: &Value) -> Tree {
    let roots: Vec<Value> = match tree {
        Value::Array(a) => a.clone(),
        other => vec![other.clone()],
    };
    let frame_of = |v: &Value| {
        let f = v.get("frame")?;
        Some(Frame {
            x: f["x"].as_f64()?,
            y: f["y"].as_f64()?,
            width: f["width"].as_f64()?,
            height: f["height"].as_f64()?,
        })
    };
    let screen = roots
        .iter()
        .find_map(|r| frame_of(r).filter(|f| f.width > 0.0 && f.height > 0.0))
        .map(|f| Frame {
            x: 0.0,
            y: 0.0,
            ..f
        })
        .unwrap_or(Frame {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        });
    let mut elements = vec![];
    let mut todo: Vec<&Value> = roots.iter().rev().collect();
    while let Some(node) = todo.pop() {
        if elements.len() >= MOST {
            break;
        }
        if let Some(frame) =
            frame_of(node).filter(|f| f.width > 0.0 && f.height > 0.0 && !f.same(&screen))
        {
            let label = Some(text(node, "AXLabel"))
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| text(node, "title"));
            let role = Some(text(node, "role_description"))
                .filter(|r| !r.is_empty())
                .or_else(|| Some(text(node, "role")).filter(|r| !r.is_empty()))
                .unwrap_or_else(|| text(node, "type"));
            elements.push(Element {
                label,
                value: text(node, "AXValue"),
                kind: role,
                id: text(node, "AXUniqueId"),
                enabled: node.get("enabled") != Some(&Value::Bool(false)),
                focused: node.get("focused") == Some(&Value::Bool(true)),
                frame,
                selector: iphone_selector(node),
            });
        }
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            todo.extend(children.iter().rev());
        }
    }
    Tree {
        screen: (screen.width, screen.height),
        elements,
        id_name: "AXUniqueId",
    }
}

fn android(nodes: &[Value]) -> Tree {
    let bounds = |v: &Value| {
        let b = v.get("parsedBounds")?;
        let (l, t) = (b["left"].as_f64()?, b["top"].as_f64()?);
        Some(Frame {
            x: l,
            y: t,
            width: (b["right"].as_f64()? - l).max(0.0),
            height: (b["bottom"].as_f64()? - t).max(0.0),
        })
    };
    // The screen is the largest of them.
    let screen = nodes
        .iter()
        .filter_map(bounds)
        .max_by(|a, b| a.area().total_cmp(&b.area()))
        .map(|f| Frame {
            x: 0.0,
            y: 0.0,
            ..f
        })
        .unwrap_or(Frame {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        });
    let elements = nodes
        .iter()
        .filter_map(|node| {
            let frame =
                bounds(node).filter(|f| f.width > 0.0 && f.height > 0.0 && !f.same(&screen))?;
            let label = Some(text(node, "contentDesc"))
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| text(node, "text"));
            Some(Element {
                label,
                value: text(node, "text"),
                kind: text(node, "className"),
                id: text(node, "resourceId"),
                enabled: node.get("enabled") != Some(&Value::Bool(false)),
                focused: node.get("focused") == Some(&Value::Bool(true)),
                frame,
                selector: android_selector(node),
            })
        })
        .take(MOST)
        .collect();
    Tree {
        screen: (screen.width, screen.height),
        elements,
        id_name: "resourceId",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_iphones_tree_is_read_and_the_smallest_under_a_point_found() {
        let tree = json!([{
            "frame": {"x": 0, "y": 0, "width": 402, "height": 874},
            "type": "Application", "AXLabel": "Maps",
            "children": [
                {"frame": {"x": 10, "y": 100, "width": 300, "height": 200}, "type": "Group", "role_description": "group",
                 "children": [{"frame": {"x": 20, "y": 110, "width": 80, "height": 40}, "type": "Button",
                               "AXLabel": "Search", "AXUniqueId": "search", "enabled": true}]},
            ]
        }]);
        let message =
            json!({"type": "elementTreeResult", "id": "limtui-tree-1", "json": tree.to_string()});
        let tree = answer(&message).unwrap().unwrap();
        assert_eq!(tree.screen, (402.0, 874.0));
        // The root, the screen's own size, is no element.
        assert_eq!(tree.elements.len(), 2);
        let button = &tree.elements[tree.at(30.0, 120.0).unwrap()];
        assert_eq!(
            (
                button.label.as_str(),
                button.id.as_str(),
                button.kind.as_str()
            ),
            ("Search", "search", "Button")
        );
        assert_eq!(tree.elements[tree.at(200.0, 250.0).unwrap()].kind, "group");
        assert_eq!(tree.at(5.0, 5.0), None);
        // What taps it, as Limrun's viewer copies it: by id, else by label and type.
        assert_eq!(
            button.selector.as_deref(),
            Some(r#"client.tapElement({ AXUniqueId: "search" })"#)
        );
        assert_eq!(tree.id_name, "AXUniqueId");
        let labelled = json!({"AXLabel": "Say \"hi\"", "type": "Button"});
        assert_eq!(
            iphone_selector(&labelled).as_deref(),
            Some(r#"client.tapElement({ AXLabel: "Say \"hi\"", type: "Button" })"#)
        );
        assert_eq!(iphone_selector(&json!({"type": "Other"})), None);
    }

    #[test]
    fn androids_nodes_are_read() {
        let message = json!({"type": "getElementTreeResult", "id": "limtui-tree-2", "payload": {"nodes": [
            {"parsedBounds": {"left": 0, "top": 0, "right": 1080, "bottom": 2400}, "className": "android.widget.FrameLayout"},
            {"parsedBounds": {"left": 40, "top": 200, "right": 540, "bottom": 300}, "className": "android.widget.TextView",
             "text": "Hello", "resourceId": "com.example:id/title"},
        ]}});
        let tree = answer(&message).unwrap().unwrap();
        assert_eq!(tree.screen, (1080.0, 2400.0));
        assert_eq!(tree.elements.len(), 1);
        assert_eq!(tree.elements[0].label, "Hello");
        assert_eq!(
            tree.elements[0].selector.as_deref(),
            Some(r#"client.tap({ selector: { resourceId: "com.example:id/title" } })"#)
        );
        assert_eq!(
            android_selector(&json!({"text": "OK"})).as_deref(),
            Some(r#"client.tap({ selector: { text: "OK" } })"#)
        );
        let failed =
            json!({"type": "getElementTreeResult", "id": "x", "error": {"message": "busy"}});
        assert_eq!(answer(&failed), Some(Err("busy".into())));
        assert_eq!(answer(&json!({"type": "clipboardChanged"})), None);
    }
}
