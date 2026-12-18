use std::path::{Path, PathBuf};

/// The game directories a map's resources are looked up in, in priority
/// order: `<game>`, `<game>_downloads`, then `valve`.
#[derive(Clone)]
pub struct GameFiles {
    game_dir: Option<PathBuf>,
    dirs: Vec<PathBuf>,
    downloads: Option<PathBuf>,
}

impl GameFiles {
    /// Derives the directories from `<game>/maps/<name>.bsp`.
    pub fn for_map(map_path: &Path) -> Self {
        match map_path.parent().and_then(Path::parent) {
            Some(game_dir) => Self::for_game_dir(game_dir),
            None => GameFiles {
                game_dir: None,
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

        GameFiles {
            game_dir: Some(game_dir.to_path_buf()),
            dirs,
            downloads,
        }
    }

    /// Rebuilds the search path with optional `<game>_addon` / `<game>_hd`
    /// and `valve_addon` / `valve_hd` overrides (matching Steam GoldSrc).
    pub fn with_content_flags(&self, hd_models: bool, custom_addons: bool) -> Self {
        let Some(game_dir) = &self.game_dir else {
            return self.clone();
        };
        let suffix = |base: &Path, ext: &str| -> Option<PathBuf> {
            let mut name = base.file_name()?.to_os_string();
            name.push(ext);
            Some(base.with_file_name(name))
        };
        let valve = game_dir.with_file_name("valve");
        let downloads = suffix(game_dir, "_downloads");
        let mut dirs = Vec::with_capacity(7);
        if custom_addons && let Some(p) = suffix(game_dir, "_addon") {
            dirs.push(p);
        }
        if hd_models && let Some(p) = suffix(game_dir, "_hd") {
            dirs.push(p);
        }
        dirs.push(game_dir.clone());
        if let Some(p) = &downloads {
            dirs.push(p.clone());
        }
        if custom_addons && let Some(p) = suffix(&valve, "_addon") {
            dirs.push(p);
        }
        if hd_models && let Some(p) = suffix(&valve, "_hd") {
            dirs.push(p);
        }
        dirs.push(valve);
        GameFiles {
            game_dir: Some(game_dir.clone()),
            dirs,
            downloads,
        }
    }

    /// The primary game directory (for example `…/cstrike`).
    pub fn game_dir(&self) -> Option<&Path> {
        self.game_dir.as_deref()
    }

    /// The files in `relative` across the game's directories; a name in an
    /// earlier directory hides the later ones.
    pub fn list(&self, relative: &str) -> Vec<PathBuf> {
        let mut found = std::collections::BTreeMap::new();
        for dir in &self.dirs {
            for entry in std::fs::read_dir(dir.join(relative))
                .into_iter()
                .flatten()
                .flatten()
            {
                found
                    .entry(entry.file_name().to_ascii_lowercase())
                    .or_insert_with(|| entry.path());
            }
        }
        found.into_values().collect()
    }

    pub fn installed(&self) -> Self {
        Self {
            game_dir: self.game_dir.clone(),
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
            game_dir: self.game_dir.clone(),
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

        let name =
            Self::local_resource_path(name).ok_or_else(|| Error::other("unsafe download path"))?;
        if !Self::downloadable(&name) {
            return Err(Error::other("unsafe download path"));
        }
        let mut path = self
            .downloads
            .clone()
            .ok_or_else(|| Error::other("no downloads directory"))?;
        let (parent, filename) = name.rsplit_once('/').unwrap_or(("", name.as_str()));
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
                Err(error) => {
                    return Err(Error::new(
                        error.kind(),
                        format!("{}: {error}", path.display()),
                    ));
                }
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
        let Some(name) = Self::local_resource_path(name) else {
            return false;
        };
        name.len() <= 255
            && name.split('/').all(|part| {
                !part.is_empty()
                    && !part.starts_with('.')
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b" _-.%$".contains(&byte))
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

    /// Turns a server resource name into a path relative to a game directory.
    /// GoldSrc often advertises sibling dirs as `../valve/sprites/foo.spr`.
    /// Anti-cheat lists use `../opengl32.dll` (file next to the gamedir).
    pub fn local_resource_path(name: &str) -> Option<String> {
        let name = name.replace('\\', "/").to_ascii_lowercase();
        let mut parts = Vec::new();
        for part in name.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    if parts.pop().is_none() {
                        parts.push("..");
                    }
                }
                part if part.starts_with('.') || part.contains(':') => return None,
                part => {
                    // Servers sometimes send `leet.mdl.` with a trailing dot.
                    let part = part.trim_end_matches('.');
                    if part.is_empty() {
                        return None;
                    }
                    if !part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b" _-.%$".contains(&byte))
                    {
                        return None;
                    }
                    parts.push(part);
                }
            }
        }
        // `../valve/sprites/x.spr` → `sprites/x.spr` across game dirs.
        // `../sprites/x.spr` → keep `sprites/x.spr` (content root, not a gamedir).
        // `../opengl32.dll` → `opengl32.dll` (Half-Life install root).
        while parts.first().is_some_and(|part| *part == "..") {
            parts.remove(0);
            if parts.is_empty() {
                return None;
            }
            if is_content_root(parts[0]) || parts.len() == 1 {
                break;
            }
            parts.remove(0); // sibling game directory name
        }
        if parts.is_empty() || parts.iter().any(|part| *part == "..") {
            return None;
        }
        Some(parts.join("/"))
    }

    /// Finds a file by a `/`-separated path relative to a game directory,
    /// ignoring ASCII case in every component: the game was made for Windows,
    /// and maps name files with whatever case the mapper typed.
    /// Paths may use `../valve/...` to reach a sibling game directory.
    pub fn find(&self, relative: &str) -> Option<PathBuf> {
        let normalized = relative.replace('\\', "/");
        if let Some((gamedir, rest)) = parent_gamedir_path(&normalized) {
            let root = self.dirs.first()?.parent()?;
            let sibling = root.join(gamedir);
            if sibling.is_dir()
                && let Some(path) = find_ignoring_case(&sibling, rest)
            {
                return Some(path);
            }
        }
        let relative = Self::local_resource_path(&normalized)?;
        if let Some(path) = self
            .dirs
            .iter()
            .find_map(|dir| find_ignoring_case(dir, &relative))
        {
            return Some(path);
        }
        // `../opengl32.dll` lives next to `cstrike/`, not inside it.
        if !relative.contains('/')
            && let Some(root) = self.dirs.first().and_then(|dir| dir.parent())
        {
            return find_ignoring_case(root, &relative);
        }
        None
    }
}

/// True for first-level folders that live inside a gamedir (`sprites/`, …),
/// as opposed to sibling gamedirs reached via `../valve/…`.
fn is_content_root(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "sprites"
            | "models"
            | "sound"
            | "maps"
            | "gfx"
            | "resource"
            | "logos"
            | "media"
            | "overviews"
            | "scripts"
            | "materials"
            | "particles"
            | "addons"
            | "cfg"
            | "cl_dlls"
            | "dlls"
            | "platform"
            | "delta"
            | "recon"
            | "errorlogs"
            | "save"
            | "valvehost"
    )
}

/// `../valve/sprites/foo.spr` → `("valve", "sprites/foo.spr")`.
fn parent_gamedir_path(name: &str) -> Option<(&str, &str)> {
    let trimmed = name.trim_start_matches('/');
    let rest = trimmed
        .strip_prefix("../")
        .or_else(|| trimmed.strip_prefix("..\\"))?;
    let (gamedir, rest) = rest.split_once(['/', '\\'])?;
    if gamedir.is_empty()
        || gamedir == "."
        || gamedir == ".."
        || gamedir.starts_with('.')
        || is_content_root(gamedir)
        || rest.is_empty()
    {
        return None;
    }
    Some((gamedir, rest))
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

    #[test]
    fn accepts_dollar_map_names() {
        assert_eq!(
            GameFiles::local_resource_path("maps/$2000$.bsp").as_deref(),
            Some("maps/$2000$.bsp")
        );
        assert!(GameFiles::downloadable("maps/$2000$.bsp"));
    }

    #[test]
    fn resolves_parent_valve_resource_paths() {
        assert_eq!(
            GameFiles::local_resource_path(r"..\valve\sprites\muzzieflash5.spr").as_deref(),
            Some("sprites/muzzieflash5.spr")
        );
        assert_eq!(
            GameFiles::local_resource_path("../sprites/gas_puff_01.spr").as_deref(),
            Some("sprites/gas_puff_01.spr")
        );
        assert_eq!(
            GameFiles::local_resource_path("../opengl32.dll").as_deref(),
            Some("opengl32.dll")
        );
        assert_eq!(
            GameFiles::local_resource_path("models/player/leet/leet.mdl.").as_deref(),
            Some("models/player/leet/leet.mdl")
        );
        let root = std::env::temp_dir().join(format!("rustclient-valve-{}", std::process::id()));
        let game = root.join("cstrike");
        let valve = root.join("valve/sprites");
        std::fs::create_dir_all(game.join("sprites")).unwrap();
        std::fs::create_dir_all(&valve).unwrap();
        std::fs::write(valve.join("muzzieflash5.spr"), b"spr").unwrap();
        std::fs::write(game.join("sprites/gas_puff_01.spr"), b"gas").unwrap();
        let files = GameFiles::for_game_dir(&game);
        let found_valve = files.find("../valve/sprites/muzzieflash5.spr");
        let found_sprites = files.find("../sprites/gas_puff_01.spr");
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found_valve, Some(valve.join("muzzieflash5.spr")));
        assert_eq!(found_sprites, Some(game.join("sprites/gas_puff_01.spr")));
    }
}
