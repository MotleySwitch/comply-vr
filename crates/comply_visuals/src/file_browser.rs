#[cfg(not(target_arch = "wasm32"))]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;
#[cfg(target_arch = "wasm32")]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
#[cfg(not(target_arch = "wasm32"))]
use std::thread;

use bevy::ecs::resource::Resource;
#[cfg(not(target_arch = "wasm32"))]
use comply_media::{
    SUPPORTED_AUDIO_EXTENSIONS, SUPPORTED_SIDECAR_EXTENSIONS, SUPPORTED_VIDEO_EXTENSIONS,
};
#[cfg(target_arch = "wasm32")]
use comply_media::{SUPPORTED_AUDIO_EXTENSIONS, SUPPORTED_VIDEO_EXTENSIONS};
use comply_media::{SidecarKind, is_supported_sidecar_filename, sidecar_kind_from_filename};
#[cfg(not(target_arch = "wasm32"))]
use directories::UserDirs;
#[cfg(not(target_arch = "wasm32"))]
use tracing::{info, warn};

/// Number of file/folder rows displayed per page inside the in-VR Intake Lobby browser.
pub const BROWSER_PAGE_SIZE: usize = 6;

/// Distinguishes storage devices/drives, navigable directories, and selectable audio/video files.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum BrowserEntryKind {
    Drive,
    Directory,
    MediaFile,
}

/// Single row rendered in the built-in VR/desktop media browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserEntry {
    pub name: String,
    pub path: PathBuf,
    pub kind: BrowserEntryKind,
}

/// Returns `true` when `path` has a supported audio or video extension.
pub fn is_supported_media_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SUPPORTED_AUDIO_EXTENSIONS.contains(&lower.as_str())
        || SUPPORTED_VIDEO_EXTENSIONS.contains(&lower.as_str())
}

/// Returns `true` when `filename` ends with a supported browser-decodable audio extension.
pub fn is_supported_audio_filename(filename: &str) -> bool {
    let Some(ext) = Path::new(filename).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SUPPORTED_AUDIO_EXTENSIONS.contains(&lower.as_str())
}

/// Returns `true` when `filename` ends with a supported video container extension.
pub fn is_supported_video_filename(filename: &str) -> bool {
    let Some(ext) = Path::new(filename).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SUPPORTED_VIDEO_EXTENSIONS.contains(&lower.as_str())
}

/// Result delivered by the browser `<input type="file">`, canvas drag-and-drop, or native sidecar picker.
#[derive(Debug, Clone)]
pub enum PickedLocalFile {
    AudioBytes { name: String, bytes: Vec<u8> },
    WebVideo { name: String },
    SidecarText { name: String, contents: String },
    Unsupported { name: String },
    Error(String),
}

/// State of the built-in directory browser used inside VR and desktop Intake Lobby.
#[derive(Resource, Debug, Clone)]
pub struct LocalFileBrowserState {
    pub current_dir: PathBuf,
    /// When `true`, displays top-level storage drives / mount roots instead of `current_dir` contents.
    pub viewing_drives: bool,
    pub entries: Vec<BrowserEntry>,
    pub page: usize,
    pub page_size: usize,
    pub selected_file: Option<PathBuf>,
    /// Raw audio bytes read 100% client-side into RAM in browser BYOM mode (never persisted).
    pub selected_audio_bytes: Option<Vec<u8>>,
    /// True when the selected browser item is a local video file backed by an `ObjectURL` (`FEAT-49`).
    pub selected_is_web_video: bool,
    /// Optional synthetic ObjectURL used in native headless tests (never persisted).
    pub selected_web_video_url: Option<String>,
    /// Manually attached in-memory sidecar `(filename, contents)` pairs (never persisted).
    pub attached_sidecars: Vec<(String, String)>,
    /// Strictly kept empty unless `PrivacyConfig.remember_recent_files` is explicitly enabled.
    pub recent_files: Vec<PathBuf>,
    pub last_error: Option<String>,
}

impl Default for LocalFileBrowserState {
    fn default() -> Self {
        let start_dir = default_media_directory();
        let mut state = Self {
            current_dir: start_dir,
            viewing_drives: false,
            entries: Vec::new(),
            page: 0,
            page_size: BROWSER_PAGE_SIZE,
            selected_file: None,
            selected_audio_bytes: None,
            selected_is_web_video: false,
            selected_web_video_url: None,
            attached_sidecars: Vec::new(),
            recent_files: Vec::new(),
            last_error: None,
        };
        state.refresh();
        state
    }
}

impl LocalFileBrowserState {
    pub fn from_dir(dir: PathBuf) -> Self {
        let mut state = Self {
            current_dir: dir,
            viewing_drives: false,
            entries: Vec::new(),
            page: 0,
            page_size: BROWSER_PAGE_SIZE,
            selected_file: None,
            selected_audio_bytes: None,
            selected_is_web_video: false,
            selected_web_video_url: None,
            attached_sidecars: Vec::new(),
            recent_files: Vec::new(),
            last_error: None,
        };
        state.refresh();
        state
    }

    /// Switches the browser listing to top-level storage devices / drives (e.g. `C:\`, `D:\`).
    pub fn open_drives_view(&mut self) {
        self.viewing_drives = true;
        self.page = 0;
        self.refresh();
    }

    /// Scans either top-level drives (`viewing_drives`) or `current_dir` for subdirectories and supported media files.
    pub fn refresh(&mut self) {
        self.entries.clear();
        self.last_error = None;

        #[cfg(target_arch = "wasm32")]
        {
            self.page = 0;
            return;
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.viewing_drives {
                self.entries = discover_root_devices();
                if self.entries.is_empty() {
                    self.last_error =
                        Some("No accessible storage drives or devices found.".to_string());
                }
                let max_page = self.total_pages().saturating_sub(1);
                self.page = self.page.min(max_page);
                return;
            }

            let read_dir = match fs::read_dir(&self.current_dir) {
                Ok(iter) => iter,
                Err(err) => {
                    self.last_error = Some(format!(
                        "Unable to read '{}': {err}",
                        self.current_dir.display()
                    ));
                    self.page = 0;
                    return;
                }
            };

            let mut dirs = Vec::new();
            let mut files = Vec::new();

            for entry in read_dir.flatten() {
                let path = entry.path();
                let Some(name_os) = path.file_name() else {
                    continue;
                };
                let name = name_os.to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }

                if path.is_dir() {
                    dirs.push(BrowserEntry {
                        name,
                        path,
                        kind: BrowserEntryKind::Directory,
                    });
                } else if path.is_file() && is_supported_media_file(&path) {
                    files.push(BrowserEntry {
                        name,
                        path,
                        kind: BrowserEntryKind::MediaFile,
                    });
                }
            }

            dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

            self.entries.extend(dirs);
            self.entries.extend(files);
            let max_page = self.total_pages().saturating_sub(1);
            self.page = self.page.min(max_page);
        }
    }

    pub fn navigate_to(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.viewing_drives = false;
            self.current_dir = dir;
            self.page = 0;
            self.refresh();
        } else {
            self.last_error = Some(format!(
                "Unable to open '{}': drive or folder is not accessible.",
                dir.display()
            ));
        }
    }

    pub fn navigate_up(&mut self) {
        if self.viewing_drives {
            self.refresh();
            return;
        }
        if let Some(parent) = self
            .current_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && *p != self.current_dir)
            .map(Path::to_path_buf)
        {
            self.navigate_to(parent);
        } else {
            self.open_drives_view();
        }
    }

    pub fn select_file(&mut self, path: PathBuf, remember_recent: bool) {
        if let Some(parent) = path.parent()
            && parent.is_dir()
            && parent != self.current_dir
        {
            self.viewing_drives = false;
            self.current_dir = parent.to_path_buf();
            self.page = 0;
            self.refresh();
        }

        if remember_recent {
            self.recent_files.retain(|p| p != &path);
            self.recent_files.insert(0, path.clone());
            self.recent_files.truncate(8);
        } else {
            self.recent_files.clear();
        }

        self.selected_audio_bytes = None;
        self.selected_is_web_video = false;
        self.selected_web_video_url = None;
        clear_selected_web_video_file();
        self.selected_file = Some(path);
    }

    /// Stores user-selected local audio bytes purely in RAM for client-side playback (`FEAT-48`).
    pub fn set_memory_audio(&mut self, name: String, bytes: Vec<u8>) {
        self.selected_file = Some(PathBuf::from(name));
        self.selected_audio_bytes = Some(bytes);
        self.selected_is_web_video = false;
        self.selected_web_video_url = None;
        clear_selected_web_video_file();
        self.recent_files.clear();
        self.last_error = None;
    }

    /// Marks a local browser video `File` as selected (`ObjectURL` allocated on Start, `FEAT-49`).
    pub fn set_web_video(&mut self, name: String) {
        self.selected_file = Some(PathBuf::from(name));
        self.selected_audio_bytes = None;
        self.selected_is_web_video = true;
        self.recent_files.clear();
        self.last_error = None;
    }

    /// Creates a privacy-preserving `blob:` ObjectURL for the currently selected local browser video file.
    pub fn create_web_video_object_url(&self) -> Option<String> {
        #[cfg(target_arch = "wasm32")]
        {
            SELECTED_WEB_VIDEO_FILE.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .and_then(|file| web_sys::Url::create_object_url_with_blob(file).ok())
            })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.selected_web_video_url.clone().or_else(|| {
                self.selected_is_web_video.then(|| {
                    let name = self
                        .selected_file
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "local_video.mp4".to_string());
                    format!("blob:local/{name}")
                })
            })
        }
    }

    /// Attaches or replaces an in-memory sidecar (`.comply.toml`, `.srt`, or `.lrc`), keeping
    /// `.comply.toml` choreography composable with `.srt`/`.lrc` caption tracks.
    pub fn attach_memory_sidecar(&mut self, name: String, contents: String) {
        let incoming_kind = sidecar_kind_from_filename(&name);
        if let Some(kind) = incoming_kind {
            self.attached_sidecars
                .retain(|(existing, _)| sidecar_kind_from_filename(existing) != Some(kind));
        } else {
            self.attached_sidecars
                .retain(|(existing, _)| existing != &name);
        }
        self.attached_sidecars.push((name, contents));
        // Keep stable display order: .comply.toml first, then .srt, then .lrc.
        self.attached_sidecars
            .sort_by_key(|(n, _)| match sidecar_kind_from_filename(n) {
                Some(SidecarKind::ComplyToml) => 0u8,
                Some(SidecarKind::Srt) => 1u8,
                Some(SidecarKind::Lrc) => 2u8,
                _ => 3u8,
            });
        self.last_error = None;
    }

    /// Clears selected media, RAM-held audio bytes, web video handle, and any manually attached sidecars.
    pub fn clear_selection(&mut self) {
        self.selected_file = None;
        self.selected_audio_bytes = None;
        self.selected_is_web_video = false;
        self.selected_web_video_url = None;
        clear_selected_web_video_file();
        self.attached_sidecars.clear();
        self.last_error = None;
    }

    /// Human-readable summary of attached manual sidecars for Section I UI labels.
    pub fn sidecar_summary(&self) -> String {
        if self.attached_sidecars.is_empty() {
            "None (Fallback Mantra Bank)".to_string()
        } else {
            self.attached_sidecars
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(" + ")
        }
    }

    /// Applies one picked/dropped local file into RAM state and returns a status line.
    pub fn apply_picked_file(&mut self, picked: PickedLocalFile) -> String {
        match picked {
            PickedLocalFile::AudioBytes { name, bytes } => {
                let kb = (bytes.len() / 1024).max(1);
                self.set_memory_audio(name.clone(), bytes);
                format!("Loaded local audio in RAM: {name} ({kb} KB, 0 uploads)")
            }
            PickedLocalFile::WebVideo { name } => {
                self.set_web_video(name.clone());
                format!("Selected local video: {name} (GPU ObjectURL stream, 0 uploads)")
            }
            PickedLocalFile::SidecarText { name, contents } => {
                self.attach_memory_sidecar(name.clone(), contents);
                format!("Attached sidecar: {}", self.sidecar_summary())
            }
            PickedLocalFile::Unsupported { name } => {
                let msg = format!(
                    "Unsupported file '{name}' (expected audio, video, or .comply.toml/.srt/.lrc)"
                );
                self.last_error = Some(msg.clone());
                msg
            }
            PickedLocalFile::Error(err) => {
                self.last_error = Some(err.clone());
                err
            }
        }
    }

    pub fn enforce_privacy(&mut self, remember_recent: bool) {
        if !remember_recent {
            self.recent_files.clear();
        }
    }

    pub fn total_pages(&self) -> usize {
        if self.entries.is_empty() {
            1
        } else {
            self.entries.len().div_ceil(self.page_size.max(1))
        }
    }

    pub fn visible_entries(&self) -> &[BrowserEntry] {
        if self.entries.is_empty() {
            return &[];
        }
        let start = (self.page * self.page_size).min(self.entries.len());
        let end = (start + self.page_size).min(self.entries.len());
        &self.entries[start..end]
    }

    pub fn next_page(&mut self) {
        let max_page = self.total_pages().saturating_sub(1);
        if self.page < max_page {
            self.page += 1;
        }
    }

    pub fn prev_page(&mut self) {
        self.page = self.page.saturating_sub(1);
    }
}

/// Non-blocking file picker wrapper (`rfd` on native, `<input type="file">` + HTML5 drag-and-drop on Web).
#[derive(Resource, Default)]
pub struct NativeFilePickerState {
    #[cfg(not(target_arch = "wasm32"))]
    pending_rx: Mutex<Option<mpsc::Receiver<Option<PathBuf>>>>,
    #[cfg(not(target_arch = "wasm32"))]
    pending_sidecar_rx: Mutex<Option<mpsc::Receiver<Option<PickedLocalFile>>>>,
    #[cfg(target_arch = "wasm32")]
    web_inbox: Arc<Mutex<Vec<PickedLocalFile>>>,
    #[cfg(target_arch = "wasm32")]
    web_drop_installed: AtomicBool,
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static WEB_DROP_CLOSURES: std::cell::RefCell<Vec<wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>>> =
        std::cell::RefCell::new(Vec::new());
    static WEB_PICKER_CLOSURE: std::cell::RefCell<Option<wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>>> =
        std::cell::RefCell::new(None);
    static SELECTED_WEB_VIDEO_FILE: std::cell::RefCell<Option<web_sys::File>> =
        const { std::cell::RefCell::new(None) };
}

fn clear_selected_web_video_file() {
    #[cfg(target_arch = "wasm32")]
    SELECTED_WEB_VIDEO_FILE.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

#[cfg(target_arch = "wasm32")]
fn read_web_file_list(files: web_sys::FileList, inbox: Arc<Mutex<Vec<PickedLocalFile>>>) {
    use wasm_bindgen::JsCast;

    let count = files.length();
    for idx in 0..count {
        let Some(file) = files.item(idx) else {
            continue;
        };
        let name = file.name();
        let inbox_clone = Arc::clone(&inbox);

        if is_supported_sidecar_filename(&name) {
            let promise = file.text();
            wasm_bindgen_futures::spawn_local(async move {
                let picked = match wasm_bindgen_futures::JsFuture::from(promise).await {
                    Ok(js_val) => match js_val.as_string() {
                        Some(contents) => PickedLocalFile::SidecarText { name, contents },
                        None => PickedLocalFile::Error(format!(
                            "Failed decoding UTF-8 text from '{name}'"
                        )),
                    },
                    Err(err) => PickedLocalFile::Error(format!("Failed reading '{name}': {err:?}")),
                };
                if let Ok(mut guard) = inbox_clone.lock() {
                    guard.push(picked);
                }
            });
        } else if is_supported_video_filename(&name) {
            SELECTED_WEB_VIDEO_FILE.with(|slot| {
                *slot.borrow_mut() = Some(file);
            });
            if let Ok(mut guard) = inbox.lock() {
                guard.push(PickedLocalFile::WebVideo { name });
            }
        } else if is_supported_audio_filename(&name) {
            let promise = file.array_buffer();
            wasm_bindgen_futures::spawn_local(async move {
                let picked = match wasm_bindgen_futures::JsFuture::from(promise).await {
                    Ok(js_val) => match js_val.dyn_into::<js_sys::ArrayBuffer>() {
                        Ok(buf) => {
                            let bytes = js_sys::Uint8Array::new(&buf).to_vec();
                            PickedLocalFile::AudioBytes { name, bytes }
                        }
                        Err(err) => PickedLocalFile::Error(format!(
                            "Unexpected ArrayBuffer for '{name}': {err:?}"
                        )),
                    },
                    Err(err) => PickedLocalFile::Error(format!("Failed reading '{name}': {err:?}")),
                };
                if let Ok(mut guard) = inbox_clone.lock() {
                    guard.push(picked);
                }
            });
        } else if let Ok(mut guard) = inbox.lock() {
            guard.push(PickedLocalFile::Unsupported { name });
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn open_web_file_input(accept: &str, multiple: bool, inbox: Arc<Mutex<Vec<PickedLocalFile>>>) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Ok(el) = doc.create_element("input") else {
        return;
    };
    let Ok(input) = el.dyn_into::<web_sys::HtmlInputElement>() else {
        return;
    };
    input.set_type("file");
    input.set_accept(accept);
    input.set_multiple(multiple);

    let input_ref = input.clone();
    let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev: web_sys::Event| {
        if let Some(files) = input_ref.files() {
            read_web_file_list(files, Arc::clone(&inbox));
        }
    });
    input.set_onchange(Some(cb.as_ref().unchecked_ref()));
    WEB_PICKER_CLOSURE.with(|slot| {
        *slot.borrow_mut() = Some(cb);
    });
    input.click();
}

impl NativeFilePickerState {
    pub fn is_open(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let media_open = self
                .pending_rx
                .lock()
                .map(|guard| guard.is_some())
                .unwrap_or(false);
            let sidecar_open = self
                .pending_sidecar_rx
                .lock()
                .map(|guard| guard.is_some())
                .unwrap_or(false);
            media_open || sidecar_open
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// Installs HTML5 `dragover` and `drop` handlers on the browser window (no-op on native).
    pub fn ensure_web_drop_listeners(&self) {
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast;
            use wasm_bindgen::closure::Closure;

            if self.web_drop_installed.swap(true, Ordering::AcqRel) {
                return;
            }
            let Some(window) = web_sys::window() else {
                return;
            };

            let dragover_cb =
                Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
                    ev.prevent_default();
                });
            let _ = window
                .add_event_listener_with_callback("dragover", dragover_cb.as_ref().unchecked_ref());

            let inbox = Arc::clone(&self.web_inbox);
            let drop_cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
                ev.prevent_default();
                if let Ok(drag_ev) = ev.dyn_into::<web_sys::DragEvent>()
                    && let Some(dt) = drag_ev.data_transfer()
                    && let Some(files) = dt.files()
                {
                    read_web_file_list(files, Arc::clone(&inbox));
                }
            });
            let _ =
                window.add_event_listener_with_callback("drop", drop_cb.as_ref().unchecked_ref());

            WEB_DROP_CLOSURES.with(|list| {
                let mut list = list.borrow_mut();
                list.push(dragover_cb);
                list.push(drop_cb);
            });
        }
    }

    /// Opens the OS file dialog on native, or hidden `<input type="file">` in browser mode.
    pub fn open_dialog(&self, start_dir: PathBuf) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Ok(mut guard) = self.pending_rx.lock() else {
                return;
            };
            if guard.is_some() {
                return;
            }

            let (tx, rx) = mpsc::channel();
            *guard = Some(rx);
            drop(guard);

            let spawn_res = thread::Builder::new()
                .name("comply-file-picker".into())
                .spawn(move || {
                    let mut all_exts: Vec<&str> = Vec::with_capacity(
                        SUPPORTED_AUDIO_EXTENSIONS.len() + SUPPORTED_VIDEO_EXTENSIONS.len(),
                    );
                    all_exts.extend_from_slice(SUPPORTED_AUDIO_EXTENSIONS);
                    all_exts.extend_from_slice(SUPPORTED_VIDEO_EXTENSIONS);

                    let mut dialog = rfd::FileDialog::new()
                        .set_title("COMPLY // VR — Select Audio or Video File")
                        .add_filter("Supported Audio & Video", &all_exts)
                        .add_filter("Audio Files", SUPPORTED_AUDIO_EXTENSIONS)
                        .add_filter("Video Files", SUPPORTED_VIDEO_EXTENSIONS);

                    if start_dir.is_dir() {
                        dialog = dialog.set_directory(&start_dir);
                    }

                    let picked = dialog.pick_file();
                    let _ = tx.send(picked);
                });

            if let Err(err) = spawn_res {
                warn!(target: "comply::visuals", error = %err, "Failed to spawn native file picker thread");
                if let Ok(mut guard) = self.pending_rx.lock() {
                    *guard = None;
                }
            } else {
                info!(target: "comply::visuals", "Opened native OS file picker dialog");
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = start_dir;
            open_web_file_input(
                ".mp3,.wav,.ogg,.flac,.m4a,.aac,.opus,.mp4,.webm,.mov,.m4v,.toml,.srt,.lrc,audio/*,video/*",
                true,
                Arc::clone(&self.web_inbox),
            );
        }
    }

    /// Opens a `.comply.toml` / `.srt` / `.lrc` sidecar file picker.
    pub fn open_sidecar_dialog(&self, start_dir: PathBuf) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Ok(mut guard) = self.pending_sidecar_rx.lock() else {
                return;
            };
            if guard.is_some() {
                return;
            }

            let (tx, rx) = mpsc::channel();
            *guard = Some(rx);
            drop(guard);

            let spawn_res = thread::Builder::new()
                .name("comply-sidecar-picker".into())
                .spawn(move || {
                    let mut dialog = rfd::FileDialog::new()
                        .set_title("COMPLY // VR — Attach Sidecar (.comply.toml / .srt / .lrc)")
                        .add_filter("Sidecar Files", SUPPORTED_SIDECAR_EXTENSIONS);
                    if start_dir.is_dir() {
                        dialog = dialog.set_directory(&start_dir);
                    }
                    let outcome = dialog.pick_file().map(|path| {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        if !is_supported_sidecar_filename(&name) {
                            return PickedLocalFile::Unsupported { name };
                        }
                        match fs::read_to_string(&path) {
                            Ok(contents) => PickedLocalFile::SidecarText { name, contents },
                            Err(err) => PickedLocalFile::Error(format!(
                                "Failed reading sidecar '{name}': {err}"
                            )),
                        }
                    });
                    let _ = tx.send(outcome);
                });

            if let Err(err) = spawn_res {
                warn!(target: "comply::visuals", error = %err, "Failed to spawn sidecar file picker thread");
                if let Ok(mut guard) = self.pending_sidecar_rx.lock() {
                    *guard = None;
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = start_dir;
            open_web_file_input(".toml,.srt,.lrc", true, Arc::clone(&self.web_inbox));
        }
    }

    /// Polls for a completed native file dialog result without blocking.
    /// Returns `Some(Some(path))` if a file was picked, `Some(None)` if cancelled, or `None` if still open/idle.
    pub fn poll_result(&self) -> Option<Option<PathBuf>> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Ok(mut guard) = self.pending_rx.lock() else {
                return None;
            };
            let rx = guard.as_ref()?;
            match rx.try_recv() {
                Ok(selection) => {
                    *guard = None;
                    Some(selection)
                }
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    *guard = None;
                    Some(None)
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }

    /// Drains any newly picked/dropped local files (browser `<input type="file">`, canvas drop, or native sidecar dialog).
    pub fn poll_picked_files(&self) -> Vec<PickedLocalFile> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Ok(mut guard) = self.pending_sidecar_rx.lock() else {
                return Vec::new();
            };
            let Some(rx) = guard.as_ref() else {
                return Vec::new();
            };
            match rx.try_recv() {
                Ok(Some(file)) => {
                    *guard = None;
                    vec![file]
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    *guard = None;
                    vec![PickedLocalFile::Error(
                        "Sidecar picker cancelled.".to_string(),
                    )]
                }
                Err(mpsc::TryRecvError::Empty) => Vec::new(),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_inbox
                .lock()
                .map(|mut guard| std::mem::take(&mut *guard))
                .unwrap_or_default()
        }
    }
}

fn default_media_directory() -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(dirs) = UserDirs::new() {
            if let Some(audio) = dirs.audio_dir()
                && audio.is_dir()
            {
                return audio.to_path_buf();
            }
            if dirs.home_dir().is_dir() {
                return dirs.home_dir().to_path_buf();
            }
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }
    #[cfg(target_arch = "wasm32")]
    {
        PathBuf::from("/")
    }
}

/// Discovers top-level accessible storage drives / mount roots on the local machine.
pub fn discover_root_devices() -> Vec<BrowserEntry> {
    #[cfg(target_arch = "wasm32")]
    {
        Vec::new()
    }
    #[cfg(all(not(target_arch = "wasm32"), windows))]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLogicalDrives() -> u32;
        }

        let mask = unsafe { GetLogicalDrives() };
        let mut drives = Vec::new();
        for bit in 0..26_u32 {
            let letter = (b'A' + bit as u8) as char;
            let root = PathBuf::from(format!("{letter}:\\"));
            let present = if mask != 0 {
                (mask & (1_u32 << bit)) != 0
            } else {
                root.is_dir()
            };
            if present {
                drives.push(BrowserEntry {
                    name: format!("{letter}:\\"),
                    path: root,
                    kind: BrowserEntryKind::Drive,
                });
            }
        }
        drives
    }
    #[cfg(all(not(target_arch = "wasm32"), not(windows)))]
    {
        let mut roots: Vec<BrowserEntry> = Vec::new();
        let mut push_unique = |name: String, path: PathBuf| {
            if path.is_dir() && !roots.iter().any(|r| r.path == path) {
                roots.push(BrowserEntry {
                    name,
                    path,
                    kind: BrowserEntryKind::Drive,
                });
            }
        };

        push_unique("Root (/)".to_string(), PathBuf::from("/"));
        if let Some(dirs) = UserDirs::new() {
            push_unique("Home (~)".to_string(), dirs.home_dir().to_path_buf());
        }

        for mount_base in ["/Volumes", "/mnt", "/media"] {
            if let Ok(iter) = fs::read_dir(mount_base) {
                let mut children: Vec<_> = iter
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                children.sort();
                for path in children {
                    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                        push_unique(format!("{mount_base}/{name}"), path);
                    }
                }
            }
        }

        if let Some(user) = std::env::var_os("USER").and_then(|u| u.into_string().ok()) {
            let run_media_user = PathBuf::from("/run/media").join(user);
            if let Ok(iter) = fs::read_dir(&run_media_user) {
                let mut children: Vec<_> = iter
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                children.sort();
                for path in children {
                    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                        push_unique(format!("Media: {name}"), path);
                    }
                }
            }
        }

        roots
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn filters_supported_media_and_navigates_directories() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path();

        fs::create_dir(root.join("alpha_folder")).unwrap();
        fs::write(root.join("session_01.mp3"), b"fake").unwrap();
        fs::write(root.join("visual_loop.mp4"), b"fake").unwrap();
        fs::write(root.join("notes.txt"), b"ignore").unwrap();
        fs::write(root.join(".hidden.mp3"), b"ignore").unwrap();
        fs::write(root.join("alpha_folder").join("deep.flac"), b"fake").unwrap();

        let mut browser = LocalFileBrowserState::from_dir(root.to_path_buf());
        let names: Vec<_> = browser.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["alpha_folder", "session_01.mp3", "visual_loop.mp4"]
        );
        assert_eq!(browser.entries[0].kind, BrowserEntryKind::Directory);
        assert_eq!(browser.entries[1].kind, BrowserEntryKind::MediaFile);

        // Navigate into subdirectory.
        browser.navigate_to(root.join("alpha_folder"));
        let sub_names: Vec<_> = browser.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(sub_names, vec!["deep.flac"]);

        // Navigate back up.
        browser.navigate_up();
        assert_eq!(browser.current_dir, root);
    }

    #[test]
    fn respects_privacy_remember_recent_files_flag() {
        let dir = tempdir().expect("tempdir");
        let file = dir.path().join("private.mp3");
        fs::write(&file, b"fake").unwrap();

        let mut browser = LocalFileBrowserState::from_dir(dir.path().to_path_buf());
        browser.select_file(file.clone(), false);
        assert_eq!(browser.selected_file.as_ref(), Some(&file));
        assert!(
            browser.recent_files.is_empty(),
            "recent_files must stay empty when remember_recent_files is false"
        );

        browser.select_file(file.clone(), true);
        assert_eq!(browser.recent_files, vec![file]);

        browser.enforce_privacy(false);
        assert!(browser.recent_files.is_empty());
    }

    #[test]
    fn applies_in_memory_audio_and_composable_sidecars_then_clears_cleanly() {
        let mut browser = LocalFileBrowserState::from_dir(PathBuf::from("."));

        let audio_msg = browser.apply_picked_file(PickedLocalFile::AudioBytes {
            name: "session.mp3".to_string(),
            bytes: vec![1, 2, 3, 4],
        });
        assert!(audio_msg.contains("session.mp3"));
        assert_eq!(browser.selected_file, Some(PathBuf::from("session.mp3")));
        assert_eq!(
            browser.selected_audio_bytes.as_deref(),
            Some(&[1, 2, 3, 4][..])
        );
        assert!(browser.recent_files.is_empty());

        browser.apply_picked_file(PickedLocalFile::SidecarText {
            name: "session.srt".to_string(),
            contents: "1\n00:00:00,000 --> 00:00:02,000\nFocus\n".to_string(),
        });
        browser.apply_picked_file(PickedLocalFile::SidecarText {
            name: "session.comply.toml".to_string(),
            contents: "title = \"Test\"\n".to_string(),
        });
        assert_eq!(
            browser.sidecar_summary(),
            "session.comply.toml + session.srt"
        );

        // Replacing same kind updates rather than duplicating.
        browser.apply_picked_file(PickedLocalFile::SidecarText {
            name: "override.srt".to_string(),
            contents: "1\n00:00:01,000 --> 00:00:03,000\nReplaced\n".to_string(),
        });
        assert_eq!(
            browser.sidecar_summary(),
            "session.comply.toml + override.srt"
        );

        let unsupported_msg = browser.apply_picked_file(PickedLocalFile::Unsupported {
            name: "readme.txt".to_string(),
        });
        assert!(unsupported_msg.contains("Unsupported file"));
        assert!(browser.last_error.is_some());

        browser.clear_selection();
        assert_eq!(browser.selected_file, None);
        assert_eq!(browser.selected_audio_bytes, None);
        assert!(browser.attached_sidecars.is_empty());
        assert_eq!(browser.last_error, None);
    }

    #[test]
    fn navigating_up_from_root_opens_drives_view_and_can_enter_drive() {
        let cwd = std::env::current_dir().expect("cwd");
        let mut root = cwd.clone();
        while let Some(parent) = root
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && *p != root)
        {
            root = parent.to_path_buf();
        }

        let mut browser = LocalFileBrowserState::from_dir(root.clone());
        assert!(!browser.viewing_drives);

        // Navigating up from a drive/filesystem root switches to the Drives/Devices list.
        browser.navigate_up();
        assert!(browser.viewing_drives);
        assert!(!browser.entries.is_empty());
        assert!(
            browser
                .entries
                .iter()
                .all(|e| e.kind == BrowserEntryKind::Drive)
        );
        assert!(
            browser.entries.iter().any(|e| e.path == root),
            "drive list should contain current root {:?}",
            root
        );

        // Navigating into one of the discovered drives exits drives view into its directory contents.
        let picked_drive = browser
            .entries
            .iter()
            .find(|e| e.path == root)
            .expect("root drive present")
            .path
            .clone();
        browser.navigate_to(picked_drive.clone());
        assert!(!browser.viewing_drives);
        assert_eq!(browser.current_dir, picked_drive);
    }
}
