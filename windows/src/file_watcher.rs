/// Platform-agnostic file watcher for detecting changes to files in a directory
///
/// This module provides file watching functionality for both Windows and Linux platforms.
/// On Windows it uses ReadDirectoryChangesW with overlapped I/O.
/// On Linux it uses inotify.
///
/// The watcher automatically debounces file change events.

// Ported from Crunda's client_lib/src/file_watcher.rs.
// Road Toads: info!/err! are crate macros, no g_debug_logger import.

#[cfg(target_os = "windows")]
fn to_utf16_le_null_terminated(input: &str) -> Vec<u16> {
    let mut utf16: Vec<u16> = input.encode_utf16().collect();
    utf16.push(0); // Null terminator
    utf16
}

pub struct FileWatcher {
    t: i32,
    last_trigger_t: i32,
    path: String,

    #[cfg(target_os = "windows")]
    enabled: bool,

    #[cfg(target_os = "windows")]
    triggered_once: bool,

    #[cfg(target_os = "windows")]
    dir_handle: windows::Win32::Foundation::HANDLE,

    #[cfg(target_os = "windows")]
    event_buf: [i32; 1024],

    #[cfg(target_os = "windows")]
    overlapped_result: windows::Win32::System::IO::OVERLAPPED,

    #[cfg(target_os = "linux")]
    inotify: Option<inotify::Inotify>,
}

impl FileWatcher {
    /// Create a new file watcher for the given directory path
    ///
    /// # Arguments
    /// * `path` - Directory path to watch for file changes
    /// * `watch_for_updates` - Whether to enable file watching (typically false for release builds)
    pub fn new(path: &str, watch_for_updates: bool) -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::new_windows(path, watch_for_updates)
        }

        #[cfg(target_os = "linux")]
        {
            Self::new_linux(path, watch_for_updates)
        }
    }

    #[cfg(target_os = "windows")]
    fn new_windows(path: &str, watch_for_updates: bool) -> Self {
        unsafe {
            let mut dir_handle = windows::Win32::Foundation::HANDLE::default();

            if watch_for_updates {
                let path_le = to_utf16_le_null_terminated(path);

                dir_handle = match windows::Win32::Storage::FileSystem::CreateFileW(
                    windows::core::PCWSTR(path_le.as_ptr()),
                    1, // FILE_LIST_DIRECTORY
                    windows::Win32::Storage::FileSystem::FILE_SHARE_READ
                        | windows::Win32::Storage::FileSystem::FILE_SHARE_WRITE
                        | windows::Win32::Storage::FileSystem::FILE_SHARE_DELETE,
                    None,
                    windows::Win32::Storage::FileSystem::OPEN_EXISTING,
                    windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS
                        | windows::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED,
                    None,
                ) {
                    Ok(x) => x,
                    Err(e) => {
                        panic!("[FileWatcher] Failed to setup file watcher for {}: {:?}", path, e);
                    }
                };
            }

            Self {
                t: 0,
                last_trigger_t: 0,
                path: path.to_owned(),
                enabled: watch_for_updates,
                triggered_once: false,
                dir_handle,
                event_buf: [0; 1024],
                overlapped_result: Default::default(),
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn new_linux(path: &str, watch_for_updates: bool) -> Self {
        let inotify = if watch_for_updates {
            match inotify::Inotify::init() {
                Ok(inotify_instance) => {
                    match inotify_instance.watches().add(
                        path,
                        inotify::WatchMask::MODIFY | inotify::WatchMask::CLOSE_WRITE,
                    ) {
                        Ok(_) => {
                            info!("[FileWatcher] Linux file watching initialized for {}", path);
                            Some(inotify_instance)
                        }
                        Err(e) => {
                            err!("[FileWatcher] Failed to add inotify watch: {}", e);
                            None
                        }
                    }
                }
                Err(e) => {
                    err!("[FileWatcher] Failed to initialize inotify: {}", e);
                    None
                }
            }
        } else {
            None
        };

        Self {
            t: 0,
            last_trigger_t: 0,
            path: path.to_owned(),
            inotify,
        }
    }

    /// Check for file changes. Returns true if files have changed (with debouncing applied).
    ///
    /// This should be called every frame. It automatically handles debouncing to avoid
    /// triggering multiple times for the same file change event.
    pub fn check_for_changes(&mut self) -> bool {
        self.t += 1;

        #[cfg(target_os = "windows")]
        {
            self.check_for_changes_windows()
        }

        #[cfg(target_os = "linux")]
        {
            self.check_for_changes_linux()
        }
    }

    #[cfg(target_os = "windows")]
    fn check_for_changes_windows(&mut self) -> bool {
        if !self.enabled {
            return false;
        }

        if !self.triggered_once {
            self.trigger_read_dir();
            self.triggered_once = true;
            return false;
        }

        let read_result = self.check_for_read_dir_result();
        if read_result {
            self.trigger_read_dir();

            // Debounce: check the time delta to avoid duplicate events
            let dt = self.t - self.last_trigger_t;
            if dt > 60 {
                self.last_trigger_t = self.t;
                return true;
            }
        }

        false
    }

    #[cfg(target_os = "windows")]
    fn trigger_read_dir(&mut self) {
        unsafe {
            _ = windows::Win32::Storage::FileSystem::ReadDirectoryChangesW(
                self.dir_handle,
                self.event_buf.as_mut_ptr().cast(),
                (self.event_buf.len() * 4) as u32,
                false, // Watch subtree
                windows::Win32::Storage::FileSystem::FILE_NOTIFY_CHANGE_LAST_WRITE,
                None,
                Some(&mut self.overlapped_result),
                windows::Win32::System::IO::LPOVERLAPPED_COMPLETION_ROUTINE::None,
            )
        }
    }

    #[cfg(target_os = "windows")]
    fn check_for_read_dir_result(&mut self) -> bool {
        let mut bytes_transferred: u32 = 0;
        match unsafe {
            windows::Win32::System::IO::GetOverlappedResult(
                self.dir_handle,
                std::ptr::from_ref(&self.overlapped_result),
                std::ptr::from_mut(&mut bytes_transferred),
                false,
            )
        } {
            Ok(_) => true,
            Err(e) => {
                if e.code() == windows::core::HRESULT(-2147023900) {
                    // Incomplete IO, this is fine! Just means nothing's happened.
                } else {
                    err!("[FileWatcher] {} | {}", e.code(), e.message());
                }
                false
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn check_for_changes_linux(&mut self) -> bool {
        if let Some(inotify) = &mut self.inotify {
            let mut buffer = [0; 1024];
            match inotify.read_events(&mut buffer) {
                Ok(events) => {
                    let has_events = events.count() > 0;
                    if has_events {
                        // Debounce: only trigger if enough time has passed since last trigger
                        let dt = self.t - self.last_trigger_t;
                        if dt > 60 {
                            self.last_trigger_t = self.t;
                            return true;
                        }
                    }
                }
                Err(e) => {
                    // EAGAIN/EWOULDBLOCK means no events available, which is fine
                    if e.kind() != std::io::ErrorKind::WouldBlock {
                        err!("[FileWatcher] Error reading inotify events: {}", e);
                    }
                }
            }
        }

        false
    }

    pub fn path(&self) -> &str {
        &self.path
    }
}
