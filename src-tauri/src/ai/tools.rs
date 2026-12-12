use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ollama, projects, provider::ToolDefinition};
use crate::repository::{self, EntryKind, SearchRequest, SearchSort};

pub struct ToolRegistry<'a> {
    connection: &'a Connection,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SearchArgs {
    query: Option<String>,
    root_id: Option<i64>,
    extension: Option<String>,
    kind: Option<String>,
    minimum_size: Option<i64>,
    maximum_size: Option<i64>,
    modified_after_ns: Option<i64>,
    modified_before_ns: Option<i64>,
    sort: Option<String>,
    limit: Option<u32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EntryArgs {
    entry_id: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RootArgs {
    root_id: Option<i64>,
}

impl<'a> ToolRegistry<'a> {
    pub fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        vec![
            ollama::definition(
                "search_index",
                "Search indexed names and paths with optional metadata filters. This does not search file contents.",
                json!({
                    "query":{"type":["string","null"]},"rootId":{"type":["integer","null"]},"extension":{"type":["string","null"]},
                    "kind":{"type":["string","null"],"enum":["file","directory",null]},"minimumSize":{"type":["integer","null"]},"maximumSize":{"type":["integer","null"]},
                    "modifiedAfterNs":{"type":["integer","null"]},"modifiedBeforeNs":{"type":["integer","null"]},"sort":{"type":"string","enum":["name","largest","recently_modified"]},"limit":{"type":"integer","minimum":1,"maximum":30}
                }),
                &["query"],
            ),
            ollama::definition(
                "get_entry_metadata",
                "Read metadata for one present indexed entry.",
                json!({"entryId":{"type":"integer","minimum":1}}),
                &["entryId"],
            ),
            ollama::definition(
                "inspect_directory",
                "Read one bounded page of direct children from an indexed directory.",
                json!({"entryId":{"type":"integer","minimum":1}}),
                &["entryId"],
            ),
            ollama::definition(
                "storage_summary",
                "Summarize indexed storage totals and largest indexed directories.",
                json!({"rootId":{"type":["integer","null"]}}),
                &["rootId"],
            ),
            ollama::definition(
                "identify_projects",
                "Find likely projects from indexed project markers and source file metadata. Results are heuristic.",
                json!({"rootId":{"type":["integer","null"]}}),
                &["rootId"],
            ),
            ollama::definition(
                "find_exact_duplicates",
                "Inspect exact duplicates. Reuse fresh results or run a bounded read-only hash analysis over indexed files in active selected locations. Candidate file bytes are read for hashing, never modified.",
                json!({}),
                &[],
            ),
            ollama::definition(
                "propose_organization",
                "Create a read-only, heuristic organization proposal for one indexed directory. It returns source and destination suggestions only and never changes files.",
                json!({"entryId":{"type":"integer","minimum":1}}),
                &["entryId"],
            ),
        ]
    }

    pub fn call(&self, name: &str, arguments: &Value) -> Result<Value, String> {
        match name {
            "search_index" => self.search(arguments),
            "get_entry_metadata" => self.metadata(arguments),
            "inspect_directory" => self.inspect_directory(arguments),
            "storage_summary" => self.storage(arguments),
            "identify_projects" => self.projects(arguments),
            "find_exact_duplicates" => self.duplicates(arguments),
            "propose_organization" => self.propose(arguments),
            _ => Err(
                "The assistant requested an unavailable tool. Try rephrasing the question.".into(),
            ),
        }
    }

    fn search(&self, value: &Value) -> Result<Value, String> {
        let args: SearchArgs = serde_json::from_value(value.clone())
            .map_err(|_| "Invalid indexed search request.".to_string())?;
        if args.query.as_ref().is_some_and(|query| query.len() > 160)
            || args.extension.as_ref().is_some_and(|ext| ext.len() > 20)
            || args.minimum_size.is_some_and(|size| size < 0)
            || args.maximum_size.is_some_and(|size| size < 0)
            || args.limit.unwrap_or(12) > 30
        {
            return Err("Search filters exceed Atlas's request limits.".into());
        }
        if let Some(root_id) = args.root_id {
            self.require_active_root(root_id)?;
        }
        let kind = match args.kind.as_deref() {
            Some("file") => Some(EntryKind::File),
            Some("directory") => Some(EntryKind::Directory),
            None => None,
            _ => return Err("Unsupported entry kind.".into()),
        };
        let sort = match args.sort.as_deref() {
            None | Some("name") => SearchSort::Name,
            Some("largest") => SearchSort::Largest,
            Some("recently_modified") => SearchSort::RecentlyModified,
            _ => return Err("Unsupported search ordering.".into()),
        };
        let page = repository::search_entries(
            self.connection,
            &SearchRequest {
                query: args.query,
                root_id: args.root_id,
                extension: args.extension,
                kind,
                minimum_size: args.minimum_size,
                maximum_size: args.maximum_size,
                modified_after_ns: args.modified_after_ns,
                modified_before_ns: args.modified_before_ns,
                sort,
                cursor: None,
                limit: args.limit.unwrap_or(12),
            },
        )
        .map_err(|_| "Atlas could not search the current index.".to_string())?;
        serde_json::to_value(page)
            .map_err(|_| "Atlas could not encode indexed search results.".into())
    }

    fn metadata(&self, value: &Value) -> Result<Value, String> {
        let args: EntryArgs = serde_json::from_value(value.clone())
            .map_err(|_| "Invalid entry metadata request.".to_string())?;
        let row = self.connection.query_row("SELECT e.entry_id,e.root_id,r.canonical_path,e.entry_kind,e.canonical_path,e.relative_path,e.name,e.extension,e.size_bytes,e.created_at_ns,e.modified_at_ns,s.state,s.coverage_complete FROM indexed_entries e JOIN selected_roots r ON r.root_id=e.root_id LEFT JOIN scan_runs s ON s.scan_id=(SELECT MAX(x.scan_id) FROM scan_runs x WHERE x.root_id=e.root_id) WHERE e.entry_id=?1 AND e.entry_state='present' AND r.is_active=1", [args.entry_id], |row| Ok(json!({"entryId":row.get::<_,i64>(0)?,"rootId":row.get::<_,i64>(1)?,"rootPath":row.get::<_,String>(2)?,"kind":row.get::<_,String>(3)?,"path":row.get::<_,String>(4)?,"relativePath":row.get::<_,String>(5)?,"name":row.get::<_,String>(6)?,"extension":row.get::<_,Option<String>>(7)?,"sizeBytes":row.get::<_,Option<i64>>(8)?,"createdAtNs":row.get::<_,Option<i64>>(9)?,"modifiedAtNs":row.get::<_,Option<i64>>(10)?,"lastScanState":row.get::<_,Option<String>>(11)?,"coverageComplete":row.get::<_,Option<i64>>(12)?.unwrap_or(0)!=0}))).optional().map_err(|_| "Atlas could not read indexed metadata.".to_string())?;
        row.ok_or_else(|| {
            "That entry is no longer present in an active indexed location. Rescan and try again."
                .into()
        })
    }

    fn storage(&self, value: &Value) -> Result<Value, String> {
        let args: RootArgs = serde_json::from_value(value.clone())
            .map_err(|_| "Invalid storage summary request.".to_string())?;
        if let Some(root) = args.root_id {
            self.require_active_root(root)?;
        }
        let (indexed_bytes, file_count, directory_count): (i64, i64, i64) = self.connection.query_row(
            "SELECT COALESCE(SUM(CASE WHEN e.entry_kind='file' THEN COALESCE(e.size_bytes,0) ELSE 0 END),0),COALESCE(SUM(e.entry_kind='file'),0),COALESCE(SUM(e.entry_kind='directory'),0)
             FROM indexed_entries e JOIN selected_roots r ON r.root_id=e.root_id
             WHERE r.is_active=1 AND e.entry_state='present' AND (?1 IS NULL OR e.root_id=?1)",
            [args.root_id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))
        ).map_err(|_| "Atlas could not read indexed storage totals.".to_string())?;
        let directories =
            repository::largest_directories(self.connection, args.root_id, 0, None, None, None, 10)
                .map_err(|_| "Atlas could not read largest indexed directories.".to_string())?;
        let mut coverage = repository::get_search_coverage(self.connection)
            .map_err(|_| "Atlas could not read scan coverage.".to_string())?;
        if let Some(root_id) = args.root_id {
            coverage.retain(|root| root.root_id == root_id);
        }
        Ok(
            json!({"indexedBytes":indexed_bytes,"fileCount":file_count,"directoryCount":directory_count,"coverage":coverage,"largestDirectories":directories.results,"scopeRootId":args.root_id,"meaning":"Indexed metadata totals for the requested active selected roots; not total drive capacity or free space."}),
        )
    }

    fn inspect_directory(&self, value: &Value) -> Result<Value, String> {
        let args: EntryArgs = serde_json::from_value(value.clone())
            .map_err(|_| "Invalid directory request.".to_string())?;
        let (root_id,path,path_key,coverage):(i64,String,String,Option<i64>) = self.connection.query_row("SELECT e.root_id,e.canonical_path,e.path_key,(SELECT s.coverage_complete FROM scan_runs s WHERE s.root_id=e.root_id ORDER BY s.scan_id DESC LIMIT 1) FROM indexed_entries e JOIN selected_roots r ON r.root_id=e.root_id WHERE e.entry_id=?1 AND e.entry_kind='directory' AND e.entry_state='present' AND r.is_active=1",[args.entry_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(|_| "Atlas could not validate the indexed directory.".to_string())?.ok_or_else(|| "Choose a present indexed directory in an active location.".to_string())?;
        let mut statement=self.connection.prepare("SELECT entry_id,entry_kind,canonical_path,name,extension,size_bytes,modified_at_ns FROM indexed_entries WHERE root_id=?1 AND parent_path_key=?2 AND entry_state='present' ORDER BY entry_kind,name COLLATE NOCASE,entry_id LIMIT 31").map_err(|_| "Atlas could not prepare this directory page.".to_string())?;
        let rows=statement.query_map(params![root_id,path_key],|r|Ok(json!({"entryId":r.get::<_,i64>(0)?,"kind":r.get::<_,String>(1)?,"path":r.get::<_,String>(2)?,"name":r.get::<_,String>(3)?,"extension":r.get::<_,Option<String>>(4)?,"sizeBytes":r.get::<_,Option<i64>>(5)?,"modifiedAtNs":r.get::<_,Option<i64>>(6)?}))).map_err(|_| "Atlas could not read this directory page.".to_string())?;
        let mut entries = rows
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| "Atlas could not read this directory page.".to_string())?;
        let truncated = entries.len() > 30;
        entries.truncate(30);
        let root_path: String = self
            .connection
            .query_row(
                "SELECT canonical_path FROM selected_roots WHERE root_id=?1 AND is_active=1",
                [root_id],
                |r| r.get(0),
            )
            .map_err(|_| {
                "Atlas could not validate this directory's selected location.".to_string()
            })?;
        Ok(
            json!({"rootId":root_id,"rootPath":root_path,"directoryEntryId":args.entry_id,"directoryPath":path,"entries":entries,"truncated":truncated,"coverageComplete":coverage.unwrap_or(0)!=0}),
        )
    }

    fn duplicates(&self, value: &Value) -> Result<Value, String> {
        if !value.as_object().is_some_and(|object| object.is_empty()) {
            return Err("Exact duplicate lookup takes no arguments.".into());
        }
        let analysis: Option<(i64,i64,Option<i64>)>=self.connection.query_row("SELECT analysis_id,groups_found,finished_at_unix FROM duplicate_analysis_runs WHERE state='completed' ORDER BY analysis_id DESC LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(|_| "Atlas could not read completed duplicate analysis.".to_string())?;
        let Some((analysis_id, groups, finished_at)) = analysis else {
            return Ok(
                json!({"available":false,"message":"No completed duplicate analysis is available. Start one manually from Intelligence if needed."}),
            );
        };
        let mut statement=self.connection.prepare("SELECT group_id,size_bytes,savings_bytes,member_count FROM duplicate_result_groups WHERE analysis_id=?1 ORDER BY savings_bytes DESC,group_id LIMIT 10").map_err(|_| "Atlas could not read duplicate groups.".to_string())?;
        let headers = statement
            .query_map([analysis_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|_| "Atlas could not read duplicate groups.".to_string())?;
        let mut groups_out = Vec::new();
        for header in headers {
            let (group_id, size, savings, count) =
                header.map_err(|_| "Atlas could not read a duplicate group.".to_string())?;
            let mut members_stmt=self.connection.prepare("SELECT e.entry_id,e.canonical_path,m.root_id,r.canonical_path,e.name FROM duplicate_result_members m JOIN indexed_entries e ON e.entry_id=m.entry_id JOIN selected_roots r ON r.root_id=m.root_id WHERE m.group_id=?1 AND r.is_active=1 ORDER BY m.root_id,m.path_key LIMIT 10").map_err(|_| "Atlas could not read duplicate members.".to_string())?;
            let members=members_stmt.query_map([group_id],|r|Ok(json!({"entryId":r.get::<_,i64>(0)?,"path":r.get::<_,String>(1)?,"rootId":r.get::<_,i64>(2)?,"rootPath":r.get::<_,String>(3)?,"name":r.get::<_,String>(4)?}))).map_err(|_| "Atlas could not read duplicate members.".to_string())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| "Atlas could not read duplicate members.".to_string())?;
            groups_out.push(json!({"groupId":group_id,"sizeBytes":size,"potentialSavingsBytes":savings,"memberCount":count,"members":members}));
        }
        Ok(
            json!({"available":true,"analysisId":analysis_id,"finishedAtUnix":finished_at,"totalGroups":groups,"groups":groups_out,"truncated":groups>groups_out.len() as i64,"note":"Read-only results from the latest completed analysis; a newer external change may require rescanning."}),
        )
    }

    fn projects(&self, value: &Value) -> Result<Value, String> {
        let args: RootArgs = serde_json::from_value(value.clone())
            .map_err(|_| "Invalid project identification request.".to_string())?;
        if let Some(root) = args.root_id {
            self.require_active_root(root)?;
        }
        projects::identify(self.connection, args.root_id)
            .map_err(|_| "Atlas could not inspect indexed project markers.".into())
    }

    fn propose(&self, value: &Value) -> Result<Value, String> {
        let args: EntryArgs = serde_json::from_value(value.clone())
            .map_err(|_| "Invalid organization proposal request.".to_string())?;
        let (root_id, root_path, dir_path, relative): (i64,String,String,String) = self.connection.query_row("SELECT e.root_id,r.canonical_path,e.canonical_path,e.relative_path FROM indexed_entries e JOIN selected_roots r ON r.root_id=e.root_id WHERE e.entry_id=?1 AND e.entry_kind='directory' AND e.entry_state='present' AND r.is_active=1", [args.entry_id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))).optional().map_err(|_| "Atlas could not validate the indexed directory.".to_string())?.ok_or_else(|| "Choose a present indexed directory inside an active selected location.".to_string())?;
        let prefix = if relative.is_empty() {
            String::new()
        } else {
            format!("{}\\", relative.replace('/', "\\"))
        };
        let mut statement = self.connection.prepare("SELECT entry_id,canonical_path,name,extension,size_bytes,modified_at_ns,relative_path FROM indexed_entries WHERE root_id=?1 AND entry_state='present' AND entry_kind='file' AND substr(relative_path,1,length(?2))=?2 ORDER BY relative_path COLLATE NOCASE LIMIT 81").map_err(|_| "Atlas could not prepare an organization proposal.".to_string())?;
        let rows = statement
            .query_map(params![root_id, prefix], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, String>(6)?,
                ))
            })
            .map_err(|_| "Atlas could not read indexed directory contents.".to_string())?;
        let mut suggestions = Vec::new();
        let mut destinations = std::collections::HashSet::new();
        for row in rows {
            let (entry_id, path, name, extension, size, modified, _) =
                row.map_err(|_| "Atlas could not read an indexed file row.".to_string())?;
            let folder = category(extension.as_deref());
            let destination = format!(
                "{}\\{}\\{}",
                dir_path.trim_end_matches(['\\', '/']),
                folder,
                name
            );
            let destination_key = destination.replace('/', "\\").to_lowercase();
            let duplicate_target = !destinations.insert(destination_key.clone());
            let indexed_conflict:bool=self.connection.query_row("SELECT EXISTS(SELECT 1 FROM indexed_entries WHERE root_id=?1 AND path_key=?2 AND entry_state='present')",params![root_id,destination_key],|row|row.get(0)).unwrap_or(false);
            let conflict = if duplicate_target {
                "Multiple indexed files suggest the same destination."
            } else if indexed_conflict {
                "An indexed entry already has this destination path."
            } else {
                "Destination state is not checked against the live filesystem."
            };
            suggestions.push(json!({"entryId":entry_id,"sourcePath":path,"destinationPath":destination,"category":folder,"sizeBytes":size,"modifiedAtNs":modified,"reason":format!("Grouped by indexed file type ({})", extension.as_deref().unwrap_or("no extension")),"destinationConflict":conflict}));
        }
        let truncated = suggestions.len() > 30;
        suggestions.truncate(30);
        Ok(
            json!({"rootId":root_id,"rootPath":root_path,"directoryEntryId":args.entry_id,"directoryPath":dir_path,"suggestions":suggestions,"itemCount":suggestions.len(),"truncated":truncated,"readOnly":true,"notice":"Suggestions are based only on indexed metadata. Atlas has not created folders or changed files; destination state is not verified against disk."}),
        )
    }

    fn require_active_root(&self, root_id: i64) -> Result<(), String> {
        let active: bool = self
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM selected_roots WHERE root_id=?1 AND is_active=1)",
                [root_id],
                |row| row.get(0),
            )
            .map_err(|_| "Atlas could not validate the selected location.".to_string())?;
        if active {
            Ok(())
        } else {
            Err("Choose an active indexed location.".into())
        }
    }
}

fn category(extension: Option<&str>) -> &'static str {
    match extension.unwrap_or_default().to_ascii_lowercase().as_str() {
        "pdf" | "doc" | "docx" | "txt" | "rtf" | "md" => "Documents",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" => "Images",
        "mp4" | "mov" | "mkv" | "mp3" | "wav" => "Media",
        "zip" | "7z" | "rar" | "gz" => "Archives",
        "exe" | "msi" | "dmg" => "Installers",
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "java" | "cs" | "go" | "toml" | "json" => {
            "Code"
        }
        _ => "Other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations;

    fn db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        migrations::migrate(&mut c).unwrap();
        c
    }

    #[test]
    fn tool_registry_has_only_read_tools_and_rejects_unknown_names() {
        let db = db();
        let tools = ToolRegistry::new(&db);
        let names = tools
            .definitions()
            .into_iter()
            .map(|tool| tool.function.name)
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            vec![
                "search_index",
                "get_entry_metadata",
                "inspect_directory",
                "storage_summary",
                "identify_projects",
                "find_exact_duplicates",
                "propose_organization"
            ]
        );
        assert!(tools.call("execute_move", &json!({})).is_err());
        assert!(
            tools
                .call("search_index", &json!({"query":"x","command":"del"}))
                .is_err()
        );
    }

    #[test]
    fn organization_proposal_has_no_filesystem_side_effects() {
        let db = db();
        db.execute("INSERT INTO selected_roots(root_id,canonical_path,path_key) VALUES(1,'C:\\fixture','c:\\fixture')", []).unwrap();
        db.execute(
            "INSERT INTO scan_runs(scan_id,root_id,state) VALUES(1,1,'completed')",
            [],
        )
        .unwrap();
        db.execute("INSERT INTO indexed_entries(entry_id,root_id,entry_kind,canonical_path,path_key,relative_path,name,last_seen_scan_id) VALUES(10,1,'directory','C:\\fixture\\Downloads','c:\\fixture\\downloads','Downloads','Downloads',1)", []).unwrap();
        db.execute("INSERT INTO indexed_entries(entry_id,root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,extension,size_bytes,last_seen_scan_id) VALUES(11,1,'file','C:\\fixture\\Downloads\\a.pdf','c:\\fixture\\downloads\\a.pdf','Downloads\\a.pdf','c:\\fixture\\downloads','a.pdf','pdf',12,1)", []).unwrap();
        let result = ToolRegistry::new(&db)
            .call("propose_organization", &json!({"entryId":10}))
            .unwrap();
        assert_eq!(
            result["suggestions"][0]["destinationPath"],
            "C:\\fixture\\Downloads\\Documents\\a.pdf"
        );
        assert_eq!(result["readOnly"], true);
        let count: i64 = db
            .query_row("SELECT COUNT(*) FROM indexed_entries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }
}
