use std::path::{Path, PathBuf};

/// The game directories a map's resources are looked up in, in priority
/// order: `<game>`, `<game>_downloads`, then `valve`.
#[derive(Clone)]
pub struct GameFiles {
    dirs: Vec<PathBuf>,
    downloads: Option<PathBuf>,
}

impl GameFiles {
    /// Derives the directories from `<game>/maps/<name>.bsp`.
    pub fn for_map(map_path: &Path) -> Self {
        match map_path.parent().and_then(Path::parent) {
            Some(game_dir) => Self::for_game_dir(game_dir),
            None => GameFiles {
                dirs: Vec::new(),
                downloads: None,
            },
        }
    }

    /// The game's own directory, then its downloads, then Half-Life's.
    pub fn for_game_dir(game_dir: &Path) -> Self {
        let mut dirs = vec![game_dir.to_path_buf()];
        let downloads = game_dir.file_name().map(|name| {
            let mut downloads = name.to_os_string();
            downloads.push("_downloads");
            game_dir.with_file_name(downloads)
        });
        dirs.extend(downloads.iter().cloned());
        dirs.push(game_dir.with_file_name("valve"));

        GameFiles { dirs, downloads }
    }

    pub fn installed(&self) -> Self {
        Self {
            dirs: self
                .dirs
                .iter()
                .filter(|dir| Some(*dir) != self.downloads.as_ref())
                .cloned()
                .collect(),
            downloads: None,
        }
    }

    pub fn valve_fallback(&self) -> Self {
        Self {
            dirs: self.dirs.last().cloned().into_iter().collect(),
            downloads: None,
        }
    }

    pub fn spray_logos(&self) -> Vec<(String, PathBuf)> {
        let mut logos = std::collections::BTreeMap::new();
        for dir in &self.dirs {
            if let Ok(entries) = std::fs::read_dir(dir.join("logos")) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if let Some(name) = path.file_stem().and_then(|name| name.to_str())
                        && !name.eq_ignore_ascii_case("remapped")
                        && path
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("bmp"))
                    {
                        logos.entry(name.to_ascii_lowercase()).or_insert(path);
                    }
                }
            }
        }
        logos.into_iter().collect()
    }

    pub fn installed_maps(&self) -> Vec<String> {
        let mut maps = std::collections::BTreeSet::new();
        for dir in &self.dirs {
            if let Ok(entries) = std::fs::read_dir(dir.join("maps")) {
                maps.extend(entries.flatten().filter_map(|entry| {
                    let name = entry.file_name().into_string().ok()?;
                    let (name, extension) = name.rsplit_once('.')?;
                    (extension.eq_ignore_ascii_case("bsp") && entry.file_type().ok()?.is_file())
                        .then(|| name.to_ascii_lowercase())
                }));
            }
        }
        maps.into_iter().collect()
    }

    pub fn platform_resource(&self, relative: &str) -> Option<PathBuf> {
        let platform = self.dirs.first()?.with_file_name("platform");
        find_ignoring_case(&platform, relative)
    }

    pub fn save_download(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::{Error, Write};

        if !Self::downloadable(name) {
            return Err(Error::other("unsafe download path"));
        }
        let mut path = self
            .downloads
            .clone()
            .ok_or_else(|| Error::other("no downloads directory"))?;
        let (parent, filename) = name.rsplit_once('/').unwrap_or(("", name));
        for component in
            std::iter::once("").chain(parent.split('/').filter(|part| !part.is_empty()))
        {
            if !component.is_empty() {
                path.push(component);
            }
            match std::fs::create_dir(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if !std::fs::symlink_metadata(&path)?.is_dir() {
                        return Err(Error::other("download directory is not a directory"));
                    }
                }
                Err(error) => return Err(error),
            }
        }
        let temporary = path.join(format!(".{filename}.{}.part", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let result = file
            .write_all(bytes)
            .and_then(|()| std::fs::hard_link(&temporary, path.join(filename)));
        let cleanup = std::fs::remove_file(temporary);
        result.and(cleanup)
    }

    pub fn downloadable(name: &str) -> bool {
        name.len() <= 255
            && name.split('/').all(|part| {
                !part.is_empty()
                    && !part.starts_with('.')
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b" _-.%".contains(&byte))
            })
            && name.rsplit_once('.').is_some_and(|(_, extension)| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "bsp"
                        | "mdl"
                        | "spr"
                        | "wav"
                        | "mp3"
                        | "wad"
                        | "tga"
                        | "bmp"
                        | "pcx"
                        | "txt"
                        | "sc"
                        | "res"
                )
            })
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
