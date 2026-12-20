//! The documents opened lately, for the Open Recent menu.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How many documents the menu holds.
const LIMIT: usize = 10;
/// The folder the `mde` command puts piped text in. The system clears those files away, so
/// they are not worth remembering.
const PIPE_FOLDER: &str = "mde-pipes";

/// The documents opened lately, newest first. It is saved as a plain list of paths.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Recent(Vec<PathBuf>);

impl Recent {
    pub fn paths(&self) -> &[PathBuf] {
        &self.0
    }

    /// Puts `path` at the top of the list. Returns whether the list changed.
    pub fn note(&mut self, path: &Path) -> bool {
        let piped = path
            .components()
            .any(|part| part.as_os_str() == PIPE_FOLDER);
        if piped || self.0.first().map(PathBuf::as_path) == Some(path) {
            return false;
        }
        self.0.retain(|known| known != path);
        self.0.insert(0, path.to_path_buf());
        self.0.truncate(LIMIT);
        true
    }

    /// Takes `path` off the list. Returns whether the list changed.
    pub fn forget(&mut self, path: &Path) -> bool {
        let before = self.0.len();
        self.0.retain(|known| known != path);
        self.0.len() != before
    }

    /// Empties the list. Returns whether the list changed.
    pub fn clear(&mut self) -> bool {
        let changed = !self.0.is_empty();
        self.0.clear();
        changed
    }
}

/// What the menu calls `path`: its name, then the folder it is in, since many documents
/// share a name such as README.md. The home folder is written as `~`.
pub fn label(path: &Path, home: Option<&Path>) -> String {
    let (Some(name), Some(folder)) = (path.file_name(), path.parent()) else {
        return path.display().to_string();
    };
    let folder = match home.and_then(|home| folder.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => folder.display().to_string(),
    };
    format!("{} in {folder}", name.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recent(paths: &[&str]) -> Recent {
        Recent(paths.iter().map(PathBuf::from).collect())
    }

    #[test]
    fn the_newest_document_is_first_and_one_opened_again_moves_to_the_top() {
        let mut list = Recent::default();
        assert!(list.note(Path::new("/docs/a.md")));
        assert!(list.note(Path::new("/docs/b.md")));
        assert!(list.note(Path::new("/docs/a.md")));
        assert_eq!(list, recent(&["/docs/a.md", "/docs/b.md"]));
    }

    #[test]
    fn opening_the_newest_document_again_changes_nothing() {
        let mut list = recent(&["/docs/a.md"]);
        assert!(!list.note(Path::new("/docs/a.md")));
        assert_eq!(list, recent(&["/docs/a.md"]));
    }

    #[test]
    fn the_list_drops_the_oldest_once_it_is_full() {
        let mut list = Recent::default();
        for number in 0..LIMIT + 3 {
            list.note(&PathBuf::from(format!("/docs/{number}.md")));
        }
        assert_eq!(list.paths().len(), LIMIT);
        assert_eq!(
            list.paths()[0],
            PathBuf::from(format!("/docs/{}.md", LIMIT + 2))
        );
        assert!(!list.paths().contains(&PathBuf::from("/docs/2.md")));
    }

    #[test]
    fn text_piped_to_the_mde_command_is_not_remembered() {
        let mut list = Recent::default();
        assert!(!list.note(Path::new("/var/folders/x/T/mde-pipes/Build log.md")));
        assert!(list.paths().is_empty());
    }

    #[test]
    fn a_document_can_be_forgotten_and_the_list_cleared() {
        let mut list = recent(&["/docs/a.md", "/docs/b.md"]);
        assert!(list.forget(Path::new("/docs/a.md")));
        assert!(!list.forget(Path::new("/docs/a.md")));
        assert_eq!(list, recent(&["/docs/b.md"]));
        assert!(list.clear());
        assert!(!list.clear());
    }

    #[test]
    fn the_menu_names_a_document_by_its_name_and_folder() {
        let home = Some(Path::new("/Users/jenny"));
        assert_eq!(
            label(Path::new("/Users/jenny/code/app/README.md"), home),
            "README.md in ~/code/app"
        );
        assert_eq!(
            label(Path::new("/Users/jenny/notes.md"), home),
            "notes.md in ~"
        );
        assert_eq!(
            label(Path::new("/srv/docs/guide.md"), home),
            "guide.md in /srv/docs"
        );
        assert_eq!(
            label(Path::new("/srv/docs/guide.md"), None),
            "guide.md in /srv/docs"
        );
    }

    #[test]
    fn the_list_is_saved_as_a_plain_list_of_paths() {
        let list = recent(&["/docs/a.md", "/docs/b.md"]);
        let saved = serde_json::to_string(&list).unwrap();
        assert_eq!(saved, r#"["/docs/a.md","/docs/b.md"]"#);
        assert_eq!(serde_json::from_str::<Recent>(&saved).unwrap(), list);
    }
}
