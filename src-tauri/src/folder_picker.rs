use std::ptr;

use windows_sys::Win32::{
    System::Com::CoTaskMemFree,
    UI::Shell::{
        BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, SHBrowseForFolderW,
        SHGetPathFromIDListEx,
    },
};

pub fn select_folder() -> Result<Option<String>, String> {
    let title = "Choose a folder for Atlas to index\0"
        .encode_utf16()
        .collect::<Vec<_>>();
    let mut display_name = [0u16; 32768];
    let browse_info = BROWSEINFOW {
        hwndOwner: ptr::null_mut(),
        pidlRoot: ptr::null_mut(),
        pszDisplayName: display_name.as_mut_ptr(),
        lpszTitle: title.as_ptr(),
        ulFlags: BIF_NEWDIALOGSTYLE | BIF_RETURNONLYFSDIRS,
        lpfn: None,
        lParam: 0,
        iImage: 0,
    };

    // SAFETY: all pointers in BROWSEINFOW refer to live, nul-terminated buffers for this call.
    let item_id = unsafe { SHBrowseForFolderW(&browse_info) };
    if item_id.is_null() {
        return Ok(None);
    }

    let mut path = [0u16; 32768];
    // SAFETY: item_id is returned by SHBrowseForFolderW and path is a writable UTF-16 buffer.
    let succeeded =
        unsafe { SHGetPathFromIDListEx(item_id, path.as_mut_ptr(), path.len() as u32, 0) };
    // SAFETY: Shell allocates the PIDL returned above with the task allocator.
    unsafe { CoTaskMemFree(item_id.cast()) };

    if succeeded == 0 {
        return Err("Atlas could not read the selected folder path.".to_string());
    }

    let length = path
        .iter()
        .position(|character| *character == 0)
        .unwrap_or(path.len());
    Ok(Some(String::from_utf16_lossy(&path[..length])))
}
