use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub fn install(from: &Path, to: &Path) -> Result<usize> {
    if !from.join("pkg").is_dir() {
        bail!(
            "{} has no pkg directory; run `cargo leptos build --release` first",
            from.display()
        );
    }
    let (source, target) = (resolve(from)?, resolve(to)?);
    if source.starts_with(&target) || target.starts_with(&source) {
        bail!(
            "{} and {} overlap; install the site somewhere outside the build output",
            from.display(),
            to.display()
        );
    }
    if to.exists() {
        fs::remove_dir_all(to).with_context(|| format!("clearing {}", to.display()))?;
    }
    copy_tree(from, to)
}

fn resolve(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return fs::canonicalize(path).with_context(|| format!("resolving {}", path.display()));
    }
    let absolute = std::path::absolute(path)?;
    match (absolute.parent(), absolute.file_name()) {
        (Some(parent), Some(name)) => Ok(resolve(parent)?.join(name)),
        _ => Ok(absolute),
    }
}

fn copy_tree(from: &Path, to: &Path) -> Result<usize> {
    fs::create_dir_all(to)?;
    let mut files = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            files += copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
            files += 1;
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("flinder-assets-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn install_copies_the_tree_and_replaces_stale_files() {
        let root = scratch("copy");
        let from = root.join("from");
        let to = root.join("to");
        fs::create_dir_all(from.join("pkg")).unwrap();
        fs::write(from.join("pkg/flinder.js"), "js").unwrap();
        fs::write(from.join("favicon.ico"), "ico").unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("stale.txt"), "old").unwrap();
        let files = install(&from, &to).unwrap();
        assert_eq!(files, 2);
        assert_eq!(fs::read_to_string(to.join("pkg/flinder.js")).unwrap(), "js");
        assert!(!to.join("stale.txt").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn install_rejects_a_source_without_a_built_site() {
        let root = scratch("missing");
        fs::create_dir_all(&root).unwrap();
        let error = install(&root, &root.join("to")).unwrap_err();
        assert!(error.to_string().contains("cargo leptos build"));
        fs::remove_dir_all(&root).unwrap();
    }

    fn built_site(root: &Path) -> std::path::PathBuf {
        let from = root.join("site");
        fs::create_dir_all(from.join("pkg")).unwrap();
        fs::write(from.join("pkg/flinder.js"), "js").unwrap();
        from
    }

    #[test]
    fn install_refuses_overlapping_source_and_target() {
        let root = scratch("overlap");
        let from = built_site(&root);
        let cases = [
            from.clone(),
            root.join("site/../site"),
            root.clone(),
            from.join("pkg/nested"),
        ];
        for to in cases {
            let error = install(&from, &to).unwrap_err();
            assert!(
                error.to_string().contains("overlap"),
                "{}: {error}",
                to.display()
            );
            assert_eq!(
                fs::read_to_string(from.join("pkg/flinder.js")).unwrap(),
                "js"
            );
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
