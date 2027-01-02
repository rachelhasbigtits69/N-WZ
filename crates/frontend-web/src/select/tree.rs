//! The selector's file tree and the selection sent back. `Node`: a folder or file; `tree`: builds folders from file
//! paths; `selected_ids`: ticked file ids, sorted and deduplicated; `walk`: depth-limited, so a deep body can't
//! exhaust the stack.

use rmlx_types::PromptFile;
use serde::Serialize;
use serde_json::Value;

const MAX_DEPTH: usize = 64;

#[derive(Debug, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Folder,
    File,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Id {
    Folder(String),
    File(usize),
}

#[derive(Debug, Serialize)]
pub struct Node {
    id: Id,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    #[serde(rename = "type")]
    kind: Kind,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<Node>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected: Option<bool>,
}

impl Node {
    fn folder(id: usize, name: String) -> Self {
        Self {
            id: Id::Folder(format!("folderNode_{id}")),
            name,
            size: None,
            kind: Kind::Folder,
            children: Vec::new(),
            selected: None,
        }
    }

    fn file(id: usize, name: String, size: u64) -> Self {
        Self { id: Id::File(id), name, size: Some(size), kind: Kind::File, children: Vec::new(), selected: Some(true) }
    }

    fn is_folder(&self, name: &str) -> bool {
        matches!(self.kind, Kind::Folder) && self.name == name
    }
}

pub fn tree(files: &[PromptFile]) -> Vec<Node> {
    let mut root: Vec<Node> = Vec::new();
    let mut folders = 0;
    for (index, file) in files.iter().enumerate() {
        let path = file.path.to_string_lossy();
        let parts: Vec<&str> = path.split(['/', '\\']).collect();
        let Some((&name, dirs)) = parts.split_last() else { continue };
        let mut children = &mut root;
        for dir in dirs {
            let at = match children.iter().position(|node| node.is_folder(dir)) {
                Some(at) => at,
                None => {
                    children.push(Node::folder(folders, (*dir).to_owned()));
                    folders += 1;
                    children.len() - 1
                }
            };
            children = &mut children[at].children;
        }
        children.push(Node::file(index, name.to_owned(), file.size));
    }
    root
}

pub fn selected_ids(value: &Value) -> Option<Vec<usize>> {
    let mut ids = Vec::new();
    walk(value, 0, &mut ids)?;
    ids.sort_unstable();
    ids.dedup();
    Some(ids)
}

fn walk(value: &Value, depth: usize, ids: &mut Vec<usize>) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    for item in value.as_array()? {
        let file = item.get("type").and_then(Value::as_str) == Some("file");
        if file
            && item.get("selected").and_then(Value::as_bool) == Some(true)
            && let Some(id) = item.get("id").and_then(Value::as_u64)
        {
            ids.push(usize::try_from(id).ok()?);
        }
        if let Some(children) = item.get("children") {
            walk(children, depth + 1, ids)?;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use rmlx_types::PromptFile;
    use serde_json::json;

    use super::{selected_ids, tree};

    #[test]
    fn the_tree_and_its_selection_match_wzml_x() {
        let files = [
            PromptFile { path: "a/b.mkv".into(), size: 300 },
            PromptFile { path: "a/c/d.srt".into(), size: 200 },
            PromptFile { path: "e.txt".into(), size: 100 },
        ];
        let tree = serde_json::to_value(tree(&files)).unwrap();
        assert_eq!(
            tree,
            json!([
                {"id": "folderNode_0", "name": "a", "type": "folder", "children": [
                    {"id": 0, "name": "b.mkv", "size": 300, "type": "file", "selected": true},
                    {"id": "folderNode_1", "name": "c", "type": "folder", "children": [
                        {"id": 1, "name": "d.srt", "size": 200, "type": "file", "selected": true}
                    ]}
                ]},
                {"id": 2, "name": "e.txt", "size": 100, "type": "file", "selected": true}
            ])
        );
        let mut sent = tree;
        sent[0]["children"][1]["children"][0]["selected"] = json!(false);
        assert_eq!(selected_ids(&sent), Some(vec![0, 2]));
    }
}
