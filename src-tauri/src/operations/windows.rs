use std::{path::Path, thread};

use windows::{
    Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::{
            Shell::{
                FILEOPERATION_FLAGS, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOFX_RECYCLEONDELETE,
                IFileOperation, IShellItem, SHCreateItemFromParsingName,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{GUID, PCWSTR},
};

/// Open an already validated indexed path in Explorer. Paths cannot come directly from UI text.
pub fn open_in_explorer(path: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let executable = wide("explorer.exe");
    let verb = wide("open");
    let parameters = wide(&format!("/select,\"{path}\""));
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(executable.as_ptr()),
            PCWSTR(parameters.as_ptr()),
            None,
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize <= 32 {
        return Err("Windows could not open this indexed item in Explorer.".into());
    }
    Ok(())
}

/// Open an explicitly selected indexed file with its registered default application.
pub fn open_with_default_app(path: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let verb = wide("open");
    let path = wide(path);
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize <= 32 {
        return Err("Windows could not open this file with its default application.".into());
    }
    Ok(())
}

pub fn open_recycle_bin() -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let verb = wide("open");
    let target = wide("shell:RecycleBinFolder");
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize <= 32 {
        return Err("Windows could not open the Recycle Bin.".into());
    }
    Ok(())
}

use super::OperationKind;

/// Performs exactly one previewed top-level item on a dedicated COM STA thread.
pub fn perform(kind: OperationKind, source: &str, destination: Option<&str>) -> Result<(), String> {
    let kind = kind;
    let source = source.to_owned();
    let destination = destination.map(str::to_owned);
    thread::Builder::new()
        .name("atlas-shell-operation".into())
        .spawn(move || unsafe {
            let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if initialized.is_err() {
                return Err("Windows could not initialize the file operation service.".to_string());
            }
            let result = perform_sta(kind, &source, destination.as_deref());
            CoUninitialize();
            result
        })
        .map_err(|_| "Atlas could not start the Windows file operation service.".to_string())?
        .join()
        .map_err(|_| "The Windows file operation service stopped unexpectedly.".to_string())?
}

unsafe fn perform_sta(
    kind: OperationKind,
    source: &str,
    destination: Option<&str>,
) -> Result<(), String> {
    let clsid = GUID::from_u128(0x3ad0557588574850927711b85bdb8e09);
    let operation: IFileOperation = unsafe { CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER) }
        .map_err(|_| "Windows could not create a file operation.".to_string())?;
    let flags = FILEOPERATION_FLAGS(
        FOF_NOCONFIRMATION.0
            | FOF_NOERRORUI.0
            | if kind == OperationKind::Delete {
                FOFX_RECYCLEONDELETE.0
            } else {
                0
            },
    );
    unsafe { operation.SetOperationFlags(flags) }
        .map_err(|_| "Windows rejected the file operation settings.".to_string())?;
    let source_item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide(source).as_ptr()), None) }
            .map_err(|_| "Windows could not resolve the reviewed source item.".to_string())?;
    match kind {
        OperationKind::Delete => unsafe { operation.DeleteItem(&source_item, None) },
        OperationKind::Rename => {
            let target =
                destination.ok_or_else(|| "The reviewed new path is missing.".to_string())?;
            let name = Path::new(target)
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| "The reviewed new name is invalid.".to_string())?;
            unsafe { operation.RenameItem(&source_item, PCWSTR(wide(name).as_ptr()), None) }
        }
        OperationKind::Move => {
            let target =
                destination.ok_or_else(|| "The reviewed destination is missing.".to_string())?;
            let parent = Path::new(target)
                .parent()
                .ok_or_else(|| "The reviewed destination folder is invalid.".to_string())?;
            let name = Path::new(target)
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| "The reviewed destination name is invalid.".to_string())?;
            let parent_item: IShellItem = unsafe {
                SHCreateItemFromParsingName(PCWSTR(wide(&parent.to_string_lossy()).as_ptr()), None)
            }
            .map_err(|_| {
                "Windows could not resolve the reviewed destination folder.".to_string()
            })?;
            unsafe {
                operation.MoveItem(
                    &source_item,
                    &parent_item,
                    PCWSTR(wide(name).as_ptr()),
                    None,
                )
            }
        }
    }
    .map_err(|_| "Windows could not perform the reviewed file operation.".to_string())?;
    unsafe { operation.PerformOperations() }
        .map_err(|_| "Windows could not complete the reviewed file operation.".to_string())?;
    if unsafe { operation.GetAnyOperationsAborted() }
        .unwrap_or_default()
        .as_bool()
    {
        return Err("Windows cancelled the file operation before completion.".into());
    }
    Ok(())
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn shell_operations_move_rename_and_recycle_only_disposable_fixture_items() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let fixture = std::env::temp_dir().join(format!("atlas-shell-fixture-{unique}"));
        let source = fixture.join("source");
        let destination = fixture.join("destination");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        let original = source.join("sample.txt");
        fs::write(&original, b"Atlas disposable test fixture\n").unwrap();
        open_in_explorer(source.to_str().unwrap()).unwrap();
        open_with_default_app(original.to_str().unwrap()).unwrap();
        let moved = destination.join("sample.txt");
        perform(
            OperationKind::Move,
            original.to_str().unwrap(),
            Some(moved.to_str().unwrap()),
        )
        .unwrap();
        assert!(!original.exists());
        assert!(moved.exists());
        let renamed = destination.join("renamed.txt");
        perform(
            OperationKind::Rename,
            moved.to_str().unwrap(),
            Some(renamed.to_str().unwrap()),
        )
        .unwrap();
        assert!(!moved.exists());
        assert!(renamed.exists());
        perform(OperationKind::Delete, renamed.to_str().unwrap(), None).unwrap();
        assert!(!renamed.exists());
        let tree = fixture.join("tree");
        fs::create_dir_all(tree.join("nested")).unwrap();
        fs::write(tree.join("nested/item.bin"), b"dummy").unwrap();
        perform(OperationKind::Delete, tree.to_str().unwrap(), None).unwrap();
        assert!(!tree.exists());
        let _ = fs::remove_dir_all(&fixture);
    }
}
