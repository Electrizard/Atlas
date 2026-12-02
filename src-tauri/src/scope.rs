use std::{
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedDirectory {
    pub canonical_path: String,
    pub path_key: String,
}

pub fn validate_selected_directory(path: &str) -> Result<ValidatedDirectory, String> {
    let supplied = Path::new(path);
    if !supplied.is_absolute() {
        return Err("Choose an absolute folder path.".to_string());
    }

    let canonical = fs::canonicalize(supplied).map_err(|_| {
        "Atlas could not access that folder. Check the path and permissions.".to_string()
    })?;
    let metadata = fs::metadata(&canonical)
        .map_err(|_| "Atlas could not read that folder's metadata.".to_string())?;
    if !metadata.is_dir() {
        return Err("Choose a folder; this path is a file.".to_string());
    }

    Ok(directory_record(canonical))
}

pub fn validate_excluded_directory(
    root_path: &str,
    excluded_path: &str,
) -> Result<ValidatedDirectory, String> {
    let root = validate_selected_directory(root_path)?;
    let excluded = validate_selected_directory(excluded_path)?;
    if !is_strict_descendant(&root.canonical_path, &excluded.canonical_path) {
        return Err("An exclusion must be a folder inside the selected root.".to_string());
    }
    Ok(excluded)
}

pub fn ensure_no_overlapping_root(
    candidate_path: &str,
    existing_paths: &[String],
) -> Result<(), String> {
    if existing_paths.iter().any(|existing| {
        same_path(candidate_path, existing)
            || is_strict_descendant(candidate_path, existing)
            || is_strict_descendant(existing, candidate_path)
    }) {
        return Err("This folder overlaps an already selected location. Add an exclusion to the existing root instead.".to_string());
    }
    Ok(())
}

pub fn is_strict_descendant(parent: &str, candidate: &str) -> bool {
    let parent_components = path_components(parent);
    let candidate_components = path_components(candidate);
    candidate_components.len() > parent_components.len()
        && candidate_components.starts_with(&parent_components)
}

fn same_path(left: &str, right: &str) -> bool {
    path_components(left) == path_components(right)
}

fn path_components(path: &str) -> Vec<String> {
    Path::new(path)
        .components()
        .map(|component| match component {
            Component::Prefix(prefix) => prefix.as_os_str().to_string_lossy().to_lowercase(),
            Component::RootDir => "\\".to_string(),
            Component::CurDir => ".".to_string(),
            Component::ParentDir => "..".to_string(),
            Component::Normal(value) => value.to_string_lossy().to_lowercase(),
        })
        .collect()
}

fn directory_record(path: PathBuf) -> ValidatedDirectory {
    let raw_path = path.to_string_lossy();
    let canonical_path = if let Some(unc) = raw_path.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{unc}")
    } else if let Some(path) = raw_path.strip_prefix("\\\\?\\") {
        path.to_string()
    } else {
        raw_path.to_string()
    };
    let path_key = canonical_path.replace('/', "\\").to_lowercase();
    ValidatedDirectory {
        canonical_path,
        path_key,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::{
        ensure_no_overlapping_root, is_strict_descendant, validate_excluded_directory,
        validate_selected_directory,
    };

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(1);

    struct TempFixture(PathBuf);

    impl TempFixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "atlas-scope-test-{}-{}",
                std::process::id(),
                NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).expect("temporary fixture directory is created");
            Self(path)
        }
    }

    impl Drop for TempFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn canonicalizes_only_existing_directories_and_rejects_files() {
        let fixture = TempFixture::new();
        let child = fixture.0.join("selected");
        fs::create_dir(&child).unwrap();
        let dummy_file = fixture.0.join("dummy.txt");
        fs::write(&dummy_file, b"fixture only").unwrap();

        let selected = validate_selected_directory(child.to_str().unwrap()).unwrap();
        assert_eq!(
            fs::canonicalize(&selected.canonical_path).unwrap(),
            fs::canonicalize(&child).unwrap()
        );
        assert!(!selected.canonical_path.starts_with("\\\\?\\"));
        assert!(validate_selected_directory(dummy_file.to_str().unwrap()).is_err());
        assert!(validate_selected_directory("relative\\folder").is_err());
    }

    #[test]
    fn exclusions_must_be_strict_descendants_with_component_boundaries() {
        let fixture = TempFixture::new();
        let root = fixture.0.join("root");
        let inside = root.join("inside");
        let sibling_prefix = fixture.0.join("root-backup");
        fs::create_dir_all(&inside).unwrap();
        fs::create_dir(&sibling_prefix).unwrap();

        assert!(
            validate_excluded_directory(root.to_str().unwrap(), inside.to_str().unwrap()).is_ok()
        );
        assert!(
            validate_excluded_directory(root.to_str().unwrap(), root.to_str().unwrap()).is_err()
        );
        assert!(
            validate_excluded_directory(root.to_str().unwrap(), sibling_prefix.to_str().unwrap())
                .is_err()
        );
        assert!(!is_strict_descendant(
            root.to_str().unwrap(),
            sibling_prefix.to_str().unwrap()
        ));
    }

    #[test]
    fn overlapping_roots_are_rejected_but_component_prefix_siblings_are_allowed() {
        let fixture = TempFixture::new();
        let root = fixture.0.join("root");
        let nested = root.join("nested");
        let sibling = fixture.0.join("root2");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir(&sibling).unwrap();
        let root = fs::canonicalize(root)
            .unwrap()
            .to_string_lossy()
            .to_string();
        let nested = fs::canonicalize(nested)
            .unwrap()
            .to_string_lossy()
            .to_string();
        let sibling = fs::canonicalize(sibling)
            .unwrap()
            .to_string_lossy()
            .to_string();

        assert!(ensure_no_overlapping_root(&nested, std::slice::from_ref(&root)).is_err());
        assert!(ensure_no_overlapping_root(&sibling, std::slice::from_ref(&root)).is_ok());
    }
}
