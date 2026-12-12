use std::collections::BTreeMap;

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::repository;

pub fn identify(connection: &Connection, root_id: Option<i64>) -> rusqlite::Result<Value> {
    let mut statement = connection.prepare(
        "SELECT e.root_id,r.canonical_path,COALESCE(p.canonical_path,r.canonical_path),
                COALESCE(p.entry_id,(SELECT re.entry_id FROM indexed_entries re WHERE re.root_id=e.root_id AND re.path_key=r.path_key AND re.entry_kind='directory' AND re.entry_state='present' LIMIT 1)),
                p.name,e.name,e.extension,e.size_bytes
         FROM indexed_entries e JOIN selected_roots r ON r.root_id=e.root_id
         LEFT JOIN indexed_entries p ON p.root_id=e.root_id AND p.path_key=e.parent_path_key AND p.entry_kind='directory' AND p.entry_state='present'
         WHERE r.is_active=1 AND e.entry_state='present' AND e.entry_kind='file' AND (?1 IS NULL OR e.root_id=?1)
           AND (lower(e.name) IN ('cargo.toml','package.json','pom.xml','build.gradle','build.gradle.kts','settings.gradle','settings.gradle.kts')
             OR lower(e.extension)='sln'
             OR lower(e.extension) IN ('rs','java','cs','py','ts','tsx','js','jsx','go','rb','php'))
         ORDER BY e.root_id,p.path_key,e.name COLLATE NOCASE LIMIT 1200"
    )?;
    let rows = statement.query_map([root_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<i64>>(3)?,
            row.get::<_, Option<String>>(4)?
                .unwrap_or_else(|| "Project root".into()),
            row.get::<_, String>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<i64>>(7)?,
        ))
    })?;
    let mut grouped: BTreeMap<
        (i64, String),
        (String, Option<i64>, String, String, Vec<String>, u32, u64),
    > = BTreeMap::new();
    let mut rows_seen = 0usize;
    for row in rows {
        rows_seen += 1;
        let (id, root, directory, directory_entry_id, name, file, extension, size) = row?;
        let candidate = grouped
            .entry((id, directory.clone()))
            .or_insert_with(|| (root, directory_entry_id, directory, name, Vec::new(), 0, 0));
        if is_marker(&file, extension.as_deref()) {
            candidate.4.push(file);
        } else {
            candidate.5 += 1;
            candidate.6 = candidate.6.saturating_add(size.unwrap_or(0).max(0) as u64);
        }
    }
    let mut candidates=grouped.into_iter().filter_map(|((root_id,_), (root_path,directory_entry_id,directory_path,name,mut markers,source_count,source_bytes))| {
        markers.sort();
        if markers.is_empty() && source_count < 3 { return None; }
        let confidence=if markers.is_empty() { "possible" } else { "marker-supported" };
        Some(json!({"rootId":root_id,"rootPath":root_path,"directoryEntryId":directory_entry_id,"directoryPath":directory_path,"projectName":name,"markers":markers,"sourceFileCount":source_count,"indexedSourceBytes":source_bytes,"confidence":confidence}))
    }).collect::<Vec<_>>();
    let truncated = rows_seen >= 1200 || candidates.len() > 40;
    candidates.truncate(40);
    let mut coverage = repository::get_search_coverage(connection)?;
    if let Some(root_id) = root_id {
        coverage.retain(|item| item.root_id == root_id);
    }
    Ok(
        json!({"candidates":candidates,"candidateCount":candidates.len(),"truncated":truncated,"coverage":coverage,"method":"Project markers are grouped with same-directory source files; source-only groups need at least three indexed files. This is a heuristic."}),
    )
}

fn is_marker(name: &str, extension: Option<&str>) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cargo.toml"
            | "package.json"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
            | "settings.gradle"
            | "settings.gradle.kts"
    ) || extension.is_some_and(|ext| ext.eq_ignore_ascii_case("sln"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_markers_group_with_source_files_and_require_evidence() {
        let mut db = Connection::open_in_memory().unwrap();
        crate::migrations::migrate(&mut db).unwrap();
        db.execute(
            "INSERT INTO selected_roots(root_id,canonical_path,path_key) VALUES(1,'C:\\f','c:\\f')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO scan_runs(scan_id,root_id,state) VALUES(1,1,'completed')",
            [],
        )
        .unwrap();
        db.execute("INSERT INTO indexed_entries(entry_id,root_id,entry_kind,canonical_path,path_key,relative_path,name,last_seen_scan_id) VALUES(10,1,'directory','C:\\f\\App','c:\\f\\app','App','App',1)",[]).unwrap();
        for (id, name, ext) in [
            (11, "Cargo.toml", "toml"),
            (12, "main.rs", "rs"),
            (13, "lib.rs", "rs"),
        ] {
            db.execute("INSERT INTO indexed_entries(entry_id,root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,extension,last_seen_scan_id) VALUES(?1,1,'file',?2,?3,?4,'c:\\f\\app',?5,?6,1)",rusqlite::params![id,format!("C:\\f\\App\\{name}"),format!("c:\\f\\app\\{}",name.to_ascii_lowercase()),format!("App\\{name}"),name,ext]).unwrap();
        }
        let result = identify(&db, None).unwrap();
        assert_eq!(result["candidateCount"], 1);
        assert_eq!(result["candidates"][0]["markers"][0], "Cargo.toml");
        assert_eq!(result["candidates"][0]["sourceFileCount"], 2);
    }
}
