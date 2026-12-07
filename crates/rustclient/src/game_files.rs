use std::path::{Path, PathBuf};

/// The game directories a map's resources are looked up in, in priority
/// order: `<game>`, `<game>_downloads`, then `valve`.
#[derive(Clone)]
pub struct GameFiles {
    dirs: Vec<PathBuf>,
}

impl GameFiles {
    /// Derives the directories from `<game>/maps/<name>.bsp`.
    pub fn for_map(map_path: &Path) -> Self {
        match map_path.parent().and_then(Path::parent) {
            Some(game_dir) => Self::for_game_dir(game_dir),
            None => GameFiles { dirs: Vec::new() },
        }
    }

    /// The game's own directory, then its downloads, then Half-Life's.
    pub fn for_game_dir(game_dir: &Path) -> Self {
        let mut dirs = vec![game_dir.to_path_buf()];
        if let Some(name) = game_dir.file_name() {
            let mut downloads = name.to_os_string();
            downloads.push("_downloads");
            dirs.push(game_dir.with_file_name(downloads));
        }
        dirs.push(game_dir.with_file_name("valve"));

        GameFiles { dirs }
    }

    /// Finds a file by a `/`-separated path relative to a game directory,
    /// ignoring ASCII case in every component: the game was made for Windows,
    /// and maps name files with whatever case the mapper typed.
    pub fn find(&self, relative: &str) -> Option<PathBuf> {
        if relative
            .split('/')
            .any(|part| part.is_empty() || matches!(part, "." | ".."))
            || relative.contains(['\\', ':'])
        {
            return None;
        }
        self.dirs
            .iter()
            .find_map(|dir| find_ignoring_case(dir, relative))
    }
}

fn find_ignoring_case(dir: &Path, relative: &str) -> Option<PathBuf> {
    let exact = dir.join(relative);
    if exact.is_file() {
        return Some(exact);
    }

    let mut path = dir.to_path_buf();
    for component in relative.split('/').filter(|part| !part.is_empty()) {
        let matching = std::fs::read_dir(&path).ok()?.flatten().find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(component)
        })?;
        path = matching.path();
    }

    path.is_file().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirs_follow_the_game_dir() {
        let files = GameFiles::for_map(Path::new("/hl/cstrike/maps/de_dust2.bsp"));

        assert_eq!(
            files.dirs,
            [
                PathBuf::from("/hl/cstrike"),
                PathBuf::from("/hl/cstrike_downloads"),
                PathBuf::from("/hl/valve"),
            ]
        );
    }

    #[test]
    fn finds_nested_file_in_any_case() {
        let root = std::env::temp_dir().join(format!("rustclient-files-{}", std::process::id()));
        let game = root.join("cstrike");
        std::fs::create_dir_all(game.join("gfx/env")).unwrap();
        std::fs::write(game.join("gfx/env/Desbk.tga"), b"x").unwrap();

        let files = GameFiles::for_map(&game.join("maps/de_dust2.bsp"));
        let found = files.find("GFX/env/desBK.tga");
        let missing = files.find("gfx/env/desft.tga");
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(found, Some(game.join("gfx/env/Desbk.tga")));
        assert_eq!(missing, None);
    }
}
