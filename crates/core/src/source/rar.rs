//! Isolated FFI loader for optional `UnRAR64.dll` zero-disk streaming.

use std::ffi::{OsStr, c_char, c_int, c_uint, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use libloading::Library;

use super::natural_sort::{
    is_supported_image_name, natural_cmp, normalized_extension, should_ignore_archive_entry,
};
use super::{ImageEntry, ImageSource, MAX_SINGLE_FILE_BYTES, SourceError, SourceKind};

const RAR_OM_LIST: c_uint = 0;
const RAR_OM_EXTRACT: c_uint = 1;
const RAR_SKIP: c_int = 0;
const RAR_TEST: c_int = 1;
const UCM_PROCESSDATA: c_uint = 1;

#[repr(C)]
struct RarOpenArchiveDataEx {
    arc_name: *const c_char,
    arc_name_w: *const u16,
    open_mode: c_uint,
    open_result: c_uint,
    cmt_buf: *mut c_char,
    cmt_buf_size: c_uint,
    cmt_size: c_uint,
    cmt_state: c_uint,
    flags: c_uint,
    callback: Option<RarCallback>,
    user_data: isize,
    reserved: [c_uint; 28],
}

#[repr(C)]
struct RarHeaderDataEx {
    arc_name: [c_char; 1024],
    arc_name_w: [u16; 1024],
    file_name: [c_char; 1024],
    file_name_w: [u16; 1024],
    flags: c_uint,
    pack_size: c_uint,
    pack_size_high: c_uint,
    unp_size: c_uint,
    unp_size_high: c_uint,
    host_os: c_uint,
    file_crc: c_uint,
    file_time: c_uint,
    unp_ver: c_uint,
    method: c_uint,
    file_attr: c_uint,
    cmt_buf: *mut c_char,
    cmt_buf_size: c_uint,
    cmt_size: c_uint,
    cmt_state: c_uint,
    dict_size: c_uint,
    hash_type: c_uint,
    hash: [u8; 32],
    redir_type: c_uint,
    redir_name: *mut u16,
    redir_name_size: c_uint,
    dir_target: c_uint,
    mtime_low: c_uint,
    mtime_high: c_uint,
    ctime_low: c_uint,
    ctime_high: c_uint,
    atime_low: c_uint,
    atime_high: c_uint,
    reserved: [c_uint; 988],
}

type RarCallback = unsafe extern "system" fn(c_uint, isize, isize, isize) -> c_int;
type FnOpenArchiveEx = unsafe extern "system" fn(*mut RarOpenArchiveDataEx) -> *mut c_void;
type FnCloseArchive = unsafe extern "system" fn(*mut c_void) -> c_int;
type FnReadHeaderEx = unsafe extern "system" fn(*mut c_void, *mut RarHeaderDataEx) -> c_int;
type FnProcessFileW =
    unsafe extern "system" fn(*mut c_void, c_int, *const u16, *const u16) -> c_int;

struct UnrarApi {
    _lib: Library,
    open_ex: FnOpenArchiveEx,
    close: FnCloseArchive,
    read_header_ex: FnReadHeaderEx,
    process_file_w: FnProcessFileW,
}

// SAFETY: UnRAR64.dll function pointers remain valid while `_lib` is held, and
// all archive accesses are serialized behind `Mutex` in `RarSource`.
unsafe impl Send for UnrarApi {}
// SAFETY: See `Send` invariant above.
unsafe impl Sync for UnrarApi {}

struct ExtractBuffer {
    bytes: Vec<u8>,
    overflowed: bool,
}

unsafe extern "system" fn memory_extract_callback(
    msg: c_uint,
    user_data: isize,
    p1: isize,
    p2: isize,
) -> c_int {
    if msg != UCM_PROCESSDATA || user_data == 0 || p1 == 0 || p2 <= 0 {
        return 1;
    }
    // SAFETY: `user_data` points to a live `ExtractBuffer` on the caller's stack for the
    // duration of `RARProcessFileW`; `p1` and `p2` are provided by UnRAR64.dll.
    let target = unsafe { &mut *(user_data as *mut ExtractBuffer) };
    let Ok(chunk_len) = usize::try_from(p2) else {
        target.overflowed = true;
        return -1;
    };
    let next_len = target.bytes.len().saturating_add(chunk_len);
    if (next_len as u64) > MAX_SINGLE_FILE_BYTES {
        target.overflowed = true;
        return -1;
    }
    // SAFETY: UnRAR64 guarantees `p1` is readable for `chunk_len` bytes during callback.
    let slice = unsafe { std::slice::from_raw_parts(p1 as *const u8, chunk_len) };
    target.bytes.extend_from_slice(slice);
    1
}

fn load_unrar_api() -> Result<Arc<UnrarApi>, SourceError> {
    let candidates = candidate_dll_paths();
    let mut loaded: Option<Library> = None;

    for candidate in candidates {
        // SAFETY: Loading a native DLL from well-known paths; symbols are resolved explicitly.
        if let Ok(lib) = unsafe { Library::new(&candidate) } {
            loaded = Some(lib);
            break;
        }
    }

    let Some(lib) = loaded else {
        return Err(SourceError::UnrarDllMissing);
    };

    // SAFETY: Standard UnRAR64.dll C ABI symbols match the declared function pointer types.
    unsafe {
        let open_ex = *lib
            .get::<FnOpenArchiveEx>(b"RAROpenArchiveEx\0")
            .map_err(|_| SourceError::UnrarDllMissing)?;
        let close = *lib
            .get::<FnCloseArchive>(b"RARCloseArchive\0")
            .map_err(|_| SourceError::UnrarDllMissing)?;
        let read_header_ex = *lib
            .get::<FnReadHeaderEx>(b"RARReadHeaderEx\0")
            .map_err(|_| SourceError::UnrarDllMissing)?;
        let process_file_w = *lib
            .get::<FnProcessFileW>(b"RARProcessFileW\0")
            .map_err(|_| SourceError::UnrarDllMissing)?;

        Ok(Arc::new(UnrarApi {
            _lib: lib,
            open_ex,
            close,
            read_header_ex,
            process_file_w,
        }))
    }
}

fn candidate_dll_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        paths.push(dir.join("UnRAR64.dll"));
    }
    paths.push(PathBuf::from(r"C:\Program Files\WinRAR\UnRAR64.dll"));
    paths.push(PathBuf::from("UnRAR64.dll"));
    paths
}

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub struct RarSource {
    archive_path: PathBuf,
    api: Arc<UnrarApi>,
    entries: Vec<ImageEntry>,
    raw_names: Vec<String>,
    io_lock: Mutex<()>,
}

impl RarSource {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        let api = load_unrar_api()?;
        let items = list_rar_entries(&api, path)?;

        let mut entries = Vec::with_capacity(items.len());
        let mut raw_names = Vec::with_capacity(items.len());
        for (idx, (name, byte_size)) in items.into_iter().enumerate() {
            let display = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_owned();
            let extension = normalized_extension(&display).unwrap_or_default();
            entries.push(ImageEntry {
                index: idx,
                display_name: display,
                location: name.clone(),
                extension,
                byte_size,
            });
            raw_names.push(name);
        }

        Ok(Self {
            archive_path: path.to_path_buf(),
            api,
            entries,
            raw_names,
            io_lock: Mutex::new(()),
        })
    }
}

fn list_rar_entries(api: &UnrarApi, path: &Path) -> Result<Vec<(String, u64)>, SourceError> {
    let wide_path = to_wide_null(path.as_os_str());
    // SAFETY: `RarOpenArchiveDataEx` is a C POD struct zero-initialized before setting fields.
    let mut open_data: RarOpenArchiveDataEx = unsafe { std::mem::zeroed() };
    open_data.arc_name_w = wide_path.as_ptr();
    open_data.open_mode = RAR_OM_LIST;

    // SAFETY: Valid initialized `open_data` pointer passed to `RAROpenArchiveEx`.
    let handle = unsafe { (api.open_ex)(&mut open_data) };
    if handle.is_null() || open_data.open_result != 0 {
        return Err(SourceError::Archive {
            path: path.to_path_buf(),
            message: format!("RAROpenArchiveEx failed (code {})", open_data.open_result),
        });
    }

    let mut items = Vec::new();
    // SAFETY: Zero-initialized `RarHeaderDataEx` reused across loop iterations.
    let mut header: RarHeaderDataEx = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: `handle` is open and `header` is a valid mutable pointer.
        let rc = unsafe { (api.read_header_ex)(handle, &mut header) };
        if rc != 0 {
            break;
        }
        let name = wide_buf_to_string(&header.file_name_w);
        let size = (u64::from(header.unp_size_high) << 32) | u64::from(header.unp_size);
        if !should_ignore_archive_entry(&name) && is_supported_image_name(&name) {
            items.push((name, size));
        }
        // SAFETY: Skipping header payload cleanly.
        let _skip =
            unsafe { (api.process_file_w)(handle, RAR_SKIP, std::ptr::null(), std::ptr::null()) };
    }
    // SAFETY: Always close valid archive handle.
    let _close = unsafe { (api.close)(handle) };

    items.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    Ok(items)
}

impl ImageSource for RarSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Rar
    }

    fn container_path(&self) -> &Path {
        &self.archive_path
    }

    fn entries(&self) -> &[ImageEntry] {
        &self.entries
    }

    fn read_bytes(&self, index: usize) -> Result<Vec<u8>, SourceError> {
        let Some(target_name) = self.raw_names.get(index) else {
            return Err(SourceError::IndexOutOfRange {
                index,
                len: self.entries.len(),
            });
        };
        let _guard = self.io_lock.lock().map_err(|_| SourceError::Archive {
            path: self.archive_path.clone(),
            message: "rar lock poisoned".to_owned(),
        })?;

        extract_rar_entry_to_mem(&self.api, &self.archive_path, target_name)
    }
}

fn extract_rar_entry_to_mem(
    api: &UnrarApi,
    path: &Path,
    target_name: &str,
) -> Result<Vec<u8>, SourceError> {
    let wide_path = to_wide_null(path.as_os_str());
    let mut extract = ExtractBuffer {
        bytes: Vec::new(),
        overflowed: false,
    };

    // SAFETY: Zero-initialized C struct with stack-pinned callback context valid until `close`.
    let mut open_data: RarOpenArchiveDataEx = unsafe { std::mem::zeroed() };
    open_data.arc_name_w = wide_path.as_ptr();
    open_data.open_mode = RAR_OM_EXTRACT;
    open_data.callback = Some(memory_extract_callback);
    open_data.user_data = (&mut extract as *mut ExtractBuffer) as isize;

    // SAFETY: Opening archive for in-memory extraction via callback.
    let handle = unsafe { (api.open_ex)(&mut open_data) };
    if handle.is_null() || open_data.open_result != 0 {
        return Err(SourceError::Archive {
            path: path.to_path_buf(),
            message: format!("RAROpenArchiveEx failed (code {})", open_data.open_result),
        });
    }

    let mut found = false;
    // SAFETY: Zero-initialized header struct.
    let mut header: RarHeaderDataEx = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: Valid handle and header pointer.
        if unsafe { (api.read_header_ex)(handle, &mut header) } != 0 {
            break;
        }
        let name = wide_buf_to_string(&header.file_name_w);
        if name == target_name {
            // SAFETY: `RAR_TEST` triggers `UCM_PROCESSDATA` callback without writing to disk.
            let rc = unsafe {
                (api.process_file_w)(handle, RAR_TEST, std::ptr::null(), std::ptr::null())
            };
            found = rc == 0 && !extract.overflowed;
            break;
        }
        // SAFETY: Advance past non-target entry.
        let _skip =
            unsafe { (api.process_file_w)(handle, RAR_SKIP, std::ptr::null(), std::ptr::null()) };
    }
    // SAFETY: Always close archive handle before returning `extract`.
    let _close = unsafe { (api.close)(handle) };

    if extract.overflowed {
        return Err(SourceError::EntryTooLarge {
            limit: MAX_SINGLE_FILE_BYTES,
            actual: MAX_SINGLE_FILE_BYTES.saturating_add(1),
        });
    }
    if !found {
        return Err(SourceError::Archive {
            path: path.to_path_buf(),
            message: format!("failed to extract RAR entry: {target_name}"),
        });
    }
    Ok(extract.bytes)
}
