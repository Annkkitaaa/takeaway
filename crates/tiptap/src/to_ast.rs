use markdown::mdast;

pub fn tiptap_json_to_mdast(json: &serde_json::Value) -> mdast::Node {
    let children = convert_content(json);
    mdast::Node::Root(mdast::Root {
        children,
        position: None,
    })
}

fn convert_content(json: &serde_json::Value) -> Vec<mdast::Node> {
    let Some(content) = json.get("content").and_then(|c| c.as_array()) else {
        return vec![];
    };

    content.iter().filter_map(convert_node).collect()
}

fn convert_node(node: &serde_json::Value) -> Option<mdast::Node> {
    let node_type = node.get("type")?.as_str()?;

    match node_type {
        "paragraph" => Some(convert_paragraph(node)),
        "heading" => Some(convert_heading(node)),
        "bulletList" => Some(convert_bullet_list(node)),
        "orderedList" => Some(convert_ordered_list(node)),
        "taskList" => Some(convert_task_list(node)),
        "listItem" => Some(convert_list_item(node, None)),
        "taskItem" => Some(convert_task_item(node)),
        "codeBlock" => Some(convert_code_block(node)),
        "blockquote" => Some(convert_blockquote(node)),
        "horizontalRule" => Some(convert_horizontal_rule()),
        "hardBreak" => Some(convert_hard_break()),
        "image" => Some(convert_image(node)),
        "text" => convert_text(node),
        t if t.starts_with("mention-") => Some(convert_mention(node)),
        _ => None,
    }
}

fn convert_paragraph(node: &serde_json::Value) -> mdast::Node {
    let children = convert_inline_content(node);
    mdast::Node::Paragraph(mdast::Paragraph {
        children,
        position: None,
    })
}

fn convert_heading(node: &serde_json::Value) -> mdast::Node {
    let depth = node
        .get("attrs")
        .and_then(|a| a.get("level"))
        .and_then(|l| l.as_u64())
        .unwrap_or(1) as u8;

    let children = convert_inline_content(node);
    mdast::Node::Heading(mdast::Heading {
        depth,
        children,
        position: None,
    })
}

fn convert_bullet_list(node: &serde_json::Value) -> mdast::Node {
    let children = convert_list_items(node);
    mdast::Node::List(mdast::List {
        ordered: false,
        start: None,
        spread: false,
        children,
        position: None,
    })
}

fn convert_ordered_list(node: &serde_json::Value) -> mdast::Node {
    let start = node
        .get("attrs")
        .and_then(|a| a.get("start"))
        .and_then(|s| s.as_u64())
        .map(|s| s as u32);

    let children = convert_list_items(node);
    mdast::Node::List(mdast::List {
        ordered: true,
        start,
        spread: false,
        children,
        position: None,
    })
}

fn convert_list_items(node: &serde_json::Value) -> Vec<mdast::Node> {
    let Some(content) = node.get("content").and_then(|c| c.as_array()) else {
        return vec![];
    };

    content
        .iter()
        .filter_map(|item| {
            let item_type = item.get("type")?.as_str()?;
            if item_type == "listItem" {
                Some(convert_list_item(item, None))
            } else {
                None
            }
        })
        .collect()
}

fn convert_task_list(node: &serde_json::Value) -> mdast::Node {
    let children = convert_task_items(node);
    mdast::Node::List(mdast::List {
        ordered: false,
        start: None,
        spread: false,
        children,
        position: None,
    })
}

fn convert_task_items(node: &serde_json::Value) -> Vec<mdast::Node> {
    let Some(content) = node.get("content").and_then(|c| c.as_array()) else {
        return vec![];
    };

    content
        .iter()
        .filter_map(|item| {
            let item_type = item.get("type")?.as_str()?;
            if item_type == "taskItem" {
                Some(convert_task_item(item))
            } else {
                None
            }
        })
        .collect()
}

fn convert_task_item(node: &serde_json::Value) -> mdast::Node {
    let checked = node
        .get("attrs")
        .and_then(|a| a.get("checked"))
        .and_then(|c| c.as_bool());
    convert_list_item(node, checked)
}

fn convert_list_item(node: &serde_json::Value, checked: Option<bool>) -> mdast::Node {
    let children = convert_content(node);
    mdast::Node::ListItem(mdast::ListItem {
        checked,
        spread: false,
        children,
        position: None,
    })
}

fn convert_code_block(node: &serde_json::Value) -> mdast::Node {
    let lang = node
        .get("attrs")
        .and_then(|a| a.get("language"))
        .and_then(|l| l.as_str())
        .map(|s| s.to_string());

    let value = node
        .get("content")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|n| n.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();

    mdast::Node::Code(mdast::Code {
        value,
        lang,
        meta: None,
        position: None,
    })
}

fn convert_blockquote(node: &serde_json::Value) -> mdast::Node {
    let children = convert_content(node);
    mdast::Node::Blockquote(mdast::Blockquote {
        children,
        position: None,
    })
}

fn convert_horizontal_rule() -> mdast::Node {
    mdast::Node::ThematicBreak(mdast::ThematicBreak { position: None })
}

fn convert_hard_break() -> mdast::Node {
    mdast::Node::Break(mdast::Break { position: None })
}

fn convert_image(node: &serde_json::Value) -> mdast::Node {
    let attrs = node.get("attrs");
    let url = attrs
        .and_then(|a| a.get("src"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();
    let alt = attrs
        .and_then(|a| a.get("alt"))
        .and_then(|a| a.as_str())
        .unwrap_or("")
        .to_string();
    let title = attrs
        .and_then(|a| a.get("title"))
        .and_then(|t| t.as_str())
        .map(|s| s.to_string());

    mdast::Node::Image(mdast::Image {
        url,
        alt,
        title,
        position: None,
    })
}

fn convert_mention(node: &serde_json::Value) -> mdast::Node {
    let attrs = node.get("attrs");
    let id = attrs
        .and_then(|a| a.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let typ = attrs
        .and_then(|a| a.get("type"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let label = attrs
        .and_then(|a| a.get("label"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    mdast::Node::Html(mdast::Html {
        value: format!(
            r#"<mention data-id="{}" data-type="{}" data-label="{}"></mention>"#,
            id, typ, label
        ),
        position: None,
    })
}

fn convert_text(node: &serde_json::Value) -> Option<mdast::Node> {
    let text = node.get("text")?.as_str()?;
    Some(mdast::Node::Text(mdast::Text {
        value: text.to_string(),
        position: None,
    }))
}

fn convert_inline_content(node: &serde_json::Value) -> Vec<mdast::Node> {
    let Some(content) = node.get("content").and_then(|c| c.as_array()) else {
        return vec![];
    };

    let mut nodes = Vec::new();
    let mut rest = content.as_slice();
    while let Some(first) = rest.first() {
        let struck = rest.iter().take_while(|node| is_struck(node)).count();
        if struck == 0 {
            nodes.extend(convert_inline_node(first));
        } else {
            nodes.extend(convert_struck(&rest[..struck]));
        }
        rest = &rest[struck.max(1)..];
    }
    nodes
}

fn is_struck(node: &serde_json::Value) -> bool {
    node["type"] == "text"
        && node["marks"]
            .as_array()
            .is_some_and(|marks| marks.iter().any(|mark| mark["type"] == "strike"))
}

/// Neighbouring struck-out texts share one pair of `~~`: `~~a~~~~b~~` does not read back. Spaces at
/// the ends go outside, where the tildes still count.
fn convert_struck(run: &[serde_json::Value]) -> Vec<mdast::Node> {
    let mut run = run.to_vec();
    for node in &mut run {
        if let Some(marks) = node["marks"].as_array_mut() {
            marks.retain(|mark| mark["type"] != "strike");
        }
    }
    let (mut before, mut after) = (String::new(), String::new());
    for node in &mut run {
        let text = node["text"].as_str().unwrap_or_default();
        let kept = text.trim_start().to_owned();
        before.push_str(&text[..text.len() - kept.len()]);
        node["text"] = kept.into();
        if node["text"] != "" {
            break;
        }
    }
    for node in run.iter_mut().rev() {
        let text = node["text"].as_str().unwrap_or_default();
        let kept = text.trim_end().to_owned();
        after.insert_str(0, &text[kept.len()..]);
        node["text"] = kept.into();
        if node["text"] != "" {
            break;
        }
    }
    let struck: Vec<_> = run
        .iter()
        .filter(|node| node["text"] != "")
        .filter_map(convert_text_with_marks)
        .collect();
    let space = |value: String| {
        (!value.is_empty()).then_some(mdast::Node::Text(mdast::Text {
            value,
            position: None,
        }))
    };
    let delete = (!struck.is_empty()).then_some(mdast::Node::Delete(mdast::Delete {
        children: struck,
        position: None,
    }));
    [space(before), delete, space(after)]
        .into_iter()
        .flatten()
        .collect()
}

fn convert_inline_node(node: &serde_json::Value) -> Option<mdast::Node> {
    let node_type = node.get("type")?.as_str()?;

    match node_type {
        "text" => convert_text_with_marks(node),
        "hardBreak" => Some(convert_hard_break()),
        "image" => Some(convert_image(node)),
        t if t.starts_with("mention-") => Some(convert_mention(node)),
        _ => None,
    }
}

fn convert_text_with_marks(node: &serde_json::Value) -> Option<mdast::Node> {
    let text = node.get("text")?.as_str()?;
    let marks = node.get("marks").and_then(|m| m.as_array());

    let text_node = mdast::Node::Text(mdast::Text {
        value: text.to_string(),
        position: None,
    });

    let Some(marks) = marks else {
        return Some(text_node);
    };

    let mut result = text_node;

    // Each mark wraps one level deeper, and there are only a few kinds.
    for mark in marks.iter().take(16).rev() {
        let mark_type = mark.get("type").and_then(|t| t.as_str());
        result = match mark_type {
            Some("bold") | Some("strong") => mdast::Node::Strong(mdast::Strong {
                children: vec![result],
                position: None,
            }),
            Some("italic") | Some("em") => mdast::Node::Emphasis(mdast::Emphasis {
                children: vec![result],
                position: None,
            }),
            Some("code") => {
                if let mdast::Node::Text(t) = result {
                    mdast::Node::InlineCode(mdast::InlineCode {
                        value: t.value,
                        position: None,
                    })
                } else {
                    result
                }
            }
            Some("link") => {
                let url = mark
                    .get("attrs")
                    .and_then(|a| a.get("href"))
                    .and_then(|h| h.as_str())
                    .unwrap_or("")
                    .to_string();
                let title = mark
                    .get("attrs")
                    .and_then(|a| a.get("title"))
                    .and_then(|t| t.as_str())
                    .map(|s| s.to_string());

                mdast::Node::Link(mdast::Link {
                    url,
                    title,
                    children: vec![result],
                    position: None,
                })
            }
            _ => result,
        };
    }

    Some(result)
}
