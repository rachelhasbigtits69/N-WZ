//! Walks a Drive folder tree once before downloading, following shortcuts. `tree`, `folder`: build it; `Item`,
//! `Folder`, `Tree`: files and folders, where same-named folders may coexist.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use rmlx_tools::files;

use crate::api::{Drive, DriveError, FOLDER, Meta};

#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub id: String,
    pub dir: PathBuf,
    pub folder: usize,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

#[derive(Debug)]
pub(crate) struct Folder {
    pub dir: PathBuf,
    pub name: String,
    pub parent: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Tree {
    pub folders: Vec<Folder>,
    pub files: Vec<Item>,
}

impl Tree {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

pub(crate) async fn tree(drive: &mut Drive, root: Meta, name: String) -> Result<Tree, DriveError> {
    let mut tree = Tree::default();
    if root.mime_type == FOLDER {
        let top = Folder { dir: PathBuf::from(files::name(&name)), name, parent: 0 };
        folder(drive, root.id, top, &mut tree).await?;
    } else {
        let size = root.size();
        tree.files.push(Item { id: root.id, dir: PathBuf::new(), folder: 0, name, mime: root.mime_type, size });
    }
    Ok(tree)
}

type Walk<'a> = Pin<Box<dyn Future<Output = Result<(), DriveError>> + Send + 'a>>;

fn folder<'a>(drive: &'a mut Drive, id: String, this: Folder, tree: &'a mut Tree) -> Walk<'a> {
    Box::pin(async move {
        let (dir, at) = (this.dir.clone(), tree.folders.len());
        tree.folders.push(this);
        let mut items = drive.children(&id).await?;
        items.sort_by(|a, b| a.name.cmp(&b.name));
        for item in items {
            let (id, mime) = match &item.shortcut_details {
                Some(target) => (target.target_id.clone(), target.target_mime_type.clone()),
                None => (item.id.clone(), item.mime_type.clone()),
            };
            if mime == FOLDER {
                let sub = Folder { dir: dir.join(files::name(&item.name)), name: item.name, parent: at };
                folder(drive, id, sub, tree).await?;
                continue;
            }
            let size = match item.shortcut_details {
                Some(_) => drive.metadata(&id).await?.size(),
                None => item.size(),
            };
            tree.files.push(Item { id, dir: dir.clone(), folder: at, name: item.name, mime, size });
        }
        Ok(())
    })
}
