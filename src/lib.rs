//! S3 Browser for OpenIDEA: a tool window to browse S3-compatible storage.
//!
//! The view is a tree of buckets → folders → objects, with toolbar buttons to
//! refresh, create buckets, upload, download and delete (deletion always asks
//! for confirmation). Requests are signed with AWS Signature V4 in pure Rust.

mod config;
mod s3;
mod sigv4;
mod xml;

use std::collections::{HashMap, HashSet};

use openidea_plugin::host;
use openidea_plugin::views::{Body, Button, TreeItem, View, ViewEvent, Viewport, Views};
use openidea_plugin::{
    Context, Error, Event, EventKind, FileDialog, Invocation, LogLevel, NotificationAction,
    NotificationLevel, Plugin, register_plugin,
};

use config::Config;

const VIEW: &str = "s3";

/// Host operating system, used to pick the "open folder" command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Os {
    Mac,
    Linux,
    Windows,
}

/// A node in the tree, identified by its id (`b:`, `f:`, `o:` prefixes).
#[derive(Clone, Debug)]
enum Node {
    Bucket(String),
    Folder { bucket: String, prefix: String },
    Object { bucket: String, key: String },
}

impl Node {
    fn parse(id: &str) -> Option<Node> {
        if let Some(name) = id.strip_prefix("b:") {
            return Some(Node::Bucket(name.to_owned()));
        }
        if let Some(rest) = id.strip_prefix("f:") {
            let (bucket, prefix) = rest.split_once(':')?;
            return Some(Node::Folder {
                bucket: bucket.to_owned(),
                prefix: prefix.to_owned(),
            });
        }
        if let Some(rest) = id.strip_prefix("o:") {
            let (bucket, key) = rest.split_once(':')?;
            return Some(Node::Object {
                bucket: bucket.to_owned(),
                key: key.to_owned(),
            });
        }
        None
    }
}

#[derive(Default)]
pub struct S3Browser {
    cfg: Option<Config>,
    /// Loaded buckets (`name`, `creation date`).
    buckets: Option<Vec<(String, String)>>,
    /// Whether buckets were loaded (an empty list differs from "not yet").
    buckets_loaded: bool,
    /// Listing cache keyed by node id (`b:name`, `f:name:prefix/`).
    listings: HashMap<String, s3::Listing>,
    /// Expanded node ids.
    expanded: HashSet<String>,
    selected: Option<String>,
    last_error: Option<String>,
    /// Path of the last downloaded file (for the "Open folder" notification action).
    last_download: Option<String>,
    /// Cached host OS (detected lazily).
    os: Option<Os>,
}

impl S3Browser {
    fn config(&mut self) -> Config {
        if self.cfg.is_none() {
            self.cfg = Some(Config::load());
        }
        self.cfg.clone().expect("just loaded")
    }

    fn invalidate(&mut self) {
        self.cfg = None;
        self.buckets = None;
        self.buckets_loaded = false;
        self.listings.clear();
        self.expanded.clear();
        self.selected = None;
        self.last_error = None;
    }

    fn load_buckets(&mut self) {
        let cfg = self.config();
        if !cfg.has_credentials() {
            self.last_error = Some(
                "S3 Browser is not configured. Set Endpoint, Access key and Secret key in \
                 Settings › Plugins › S3 Browser."
                    .into(),
            );
            self.buckets_loaded = true;
            return;
        }
        let result = {
            let _task = host::begin_task("Listing buckets", false);
            s3::list_buckets(&cfg)
        };
        match result {
            Ok(buckets) => {
                self.buckets = Some(buckets);
                self.buckets_loaded = true;
                self.last_error = None;
            }
            Err(e) => {
                self.buckets = Some(Vec::new());
                self.buckets_loaded = true;
                self.last_error = Some(e.to_string());
            }
        }
    }

    fn ensure_listing(&mut self, id: &str) {
        if self.listings.contains_key(id) {
            return;
        }
        let Some(node) = Node::parse(id) else { return };
        let (bucket, prefix) = match &node {
            Node::Bucket(b) => (b.clone(), String::new()),
            Node::Folder { bucket, prefix } => (bucket.clone(), prefix.clone()),
            Node::Object { .. } => return,
        };
        let cfg = self.config();
        let result = {
            let _task = host::begin_task("Listing objects", false);
            s3::list_objects(&cfg, &bucket, &prefix)
        };
        if let Ok(listing) = result {
            self.listings.insert(id.to_owned(), listing);
        }
    }

    /// Appends the children of `parent_id` (a bucket or folder) to `items`.
    fn children(&self, parent_id: &str, bucket: &str, items: &mut Vec<TreeItem>) {
        if !self.expanded.contains(parent_id) {
            return;
        }
        let Some(listing) = self.listings.get(parent_id) else {
            return;
        };
        for prefix in &listing.prefixes {
            let prefix = prefix.as_str();
            let id = format!("f:{bucket}:{prefix}");
            let label = prefix
                .strip_suffix('/')
                .unwrap_or(prefix)
                .rsplit('/')
                .next()
                .unwrap_or(prefix);
            items.push(
                TreeItem::new(&id, label)
                    .parent(parent_id)
                    .icon("folder")
                    .expandable(true),
            );
            self.children(&id, bucket, items);
        }
        for object in &listing.objects {
            let key = object.key.as_str();
            let id = format!("o:{bucket}:{key}");
            let label = key.rsplit('/').next().unwrap_or(key);
            let detail = format!(
                "{} · {}",
                human_size(object.size),
                short_date(&object.last_modified)
            );
            items.push(
                TreeItem::new(&id, label)
                    .parent(parent_id)
                    .icon("file")
                    .detail(&detail),
            );
        }
    }

    fn render_view(&mut self) -> View {
        if !self.buckets_loaded {
            self.load_buckets();
        }
        let expanded: Vec<String> = self.expanded.iter().cloned().collect();
        for id in &expanded {
            self.ensure_listing(id);
        }

        let cfg = self.config();
        let status = format!("{} · region {}", cfg.endpoint, cfg.region);

        if let Some(err) = self.last_error.clone() {
            return View::new(Body::Message(err))
                .button(Button::new("refresh", "Refresh").icon("refresh"))
                .status(&status);
        }

        let buckets = self.buckets.clone().unwrap_or_default();
        if buckets.is_empty() {
            return View::new(Body::Message(
                "No buckets. Click “Create bucket” to add one.".into(),
            ))
            .button(Button::new("refresh", "Refresh").icon("refresh"))
            .button(Button::new("create-bucket", "Create bucket").icon("plus"))
            .status(&status);
        }

        let mut items: Vec<TreeItem> = Vec::new();
        for (name, date) in &buckets {
            let id = format!("b:{name}");
            let date_short = short_date(date);
            let item = TreeItem::new(&id, name)
                .icon("archive")
                .detail(date_short)
                .expandable(self.expanded.contains(&id));
            items.push(item);
            self.children(&id, name, &mut items);
        }

        View::new(Body::Tree(items))
            .button(Button::new("refresh", "Refresh").icon("refresh"))
            .button(Button::new("create-bucket", "Create bucket").icon("plus"))
            .button(Button::new("upload", "Upload").icon("export"))
            .button(Button::new("download", "Download").icon("download"))
            .button(Button::new("delete", "Delete").icon("trash"))
            .status(&status)
    }

    // ---- actions -----------------------------------------------------------

    fn do_refresh(&mut self) {
        self.buckets = None;
        self.buckets_loaded = false;
        self.listings.clear();
        self.expanded.clear();
        self.last_error = None;
        self.load_buckets();
        host::refresh_view(VIEW);
    }

    fn do_create_bucket(&mut self) -> Result<(), Error> {
        let cfg = self.config();
        if !cfg.has_credentials() {
            host::notify(
                NotificationLevel::Warning,
                "S3 Browser",
                "Configure credentials first (Settings › Plugins › S3 Browser).",
            );
            return Ok(());
        }
        let Some(name) = host::input("New bucket name", None)? else {
            return Ok(());
        };
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        match s3::create_bucket(&cfg, name) {
            Ok(()) => {
                host::notify(
                    NotificationLevel::Info,
                    "S3 Browser",
                    &format!("Bucket {name} created."),
                );
                self.do_refresh();
            }
            Err(e) => host::notify(NotificationLevel::Error, "S3 Browser", &e.to_string()),
        }
        Ok(())
    }

    /// The bucket/prefix an upload should go into, for a selected node.
    fn upload_target(&self, id: &str) -> Option<(String, String)> {
        match Node::parse(id)? {
            Node::Bucket(b) => Some((b, String::new())),
            Node::Folder { bucket, prefix } => Some((bucket, prefix)),
            Node::Object { bucket, key } => Some((bucket, parent_prefix(&key))),
        }
    }

    fn do_upload(&mut self, id: Option<&str>) -> Result<(), Error> {
        let cfg = self.config();
        if !cfg.has_credentials() {
            host::notify(
                NotificationLevel::Warning,
                "S3 Browser",
                "Configure credentials first (Settings › Plugins › S3 Browser).",
            );
            return Ok(());
        }
        let Some((bucket, prefix)) = id.and_then(|i| self.upload_target(i)) else {
            host::notify(
                NotificationLevel::Warning,
                "S3 Browser",
                "Select a bucket or folder to upload into.",
            );
            return Ok(());
        };
        let Some(path) = host::pick_file("Choose a file to upload", &FileDialog::default())? else {
            return Ok(());
        };
        let bytes = match host::fs::read_bytes(&path) {
            Ok(b) => b,
            Err(Error::Denied(c)) => {
                host::notify(
                    NotificationLevel::Error,
                    "S3 Browser",
                    &format!(
                        "Reading {path} needs the {c} capability (grant “fs.read” in Settings › Plugins)."
                    ),
                );
                return Ok(());
            }
            Err(e) => {
                host::notify(NotificationLevel::Error, "S3 Browser", &e.to_string());
                return Ok(());
            }
        };
        let name = path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("object");
        let key = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}{name}")
        };
        let result = {
            let _task = host::begin_task("Uploading object", true);
            s3::put_object(&cfg, &bucket, &key, &bytes)
        };
        match result {
            Ok(()) => {
                host::notify(
                    NotificationLevel::Info,
                    "S3 Browser",
                    &format!("Uploaded s3://{bucket}/{key}"),
                );
                self.invalidate_bucket(&bucket);
                host::refresh_view(VIEW);
            }
            Err(e) => host::notify(NotificationLevel::Error, "S3 Browser", &e.to_string()),
        }
        Ok(())
    }

    fn do_download(&mut self, id: Option<&str>, ctx: &Invocation) -> Result<(), Error> {
        let cfg = self.config();
        let Some(node) = id.and_then(Node::parse) else {
            host::notify(
                NotificationLevel::Warning,
                "S3 Browser",
                "Select an object to download.",
            );
            return Ok(());
        };
        let Node::Object { bucket, key } = node else {
            host::notify(
                NotificationLevel::Warning,
                "S3 Browser",
                "Download works on objects, not buckets or folders.",
            );
            return Ok(());
        };
        let result = {
            let _task = host::begin_task("Downloading object", true);
            s3::get_object(&cfg, &bucket, &key)
        };
        let bytes = match result {
            Ok(b) => b,
            Err(e) => {
                host::notify(NotificationLevel::Error, "S3 Browser", &e.to_string());
                return Ok(());
            }
        };
        let name = key
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("object");

        // Text objects are written into the open project; binary objects fall
        // back to the plugin directory (the project API only writes text).
        if let Some(project) = ctx.project()
            && let Ok(text) = std::str::from_utf8(&bytes)
            && let Ok(root) = project.root()
        {
            let path = format!("{root}/{name}");
            let overwrite = !project.exists(&path).unwrap_or(false)
                || host::confirm(
                    "Overwrite file?",
                    &format!("{path} already exists. Overwrite it?"),
                )?;
            if overwrite {
                match project.write_file(&path, text) {
                    Ok(()) => {
                        let _ = host::open_editor(&path, None);
                        self.last_download = Some(path.clone());
                        notify_downloaded(&key, &path);
                        return Ok(());
                    }
                    Err(e) => host::notify(
                        NotificationLevel::Warning,
                        "S3 Browser",
                        &format!(
                            "Could not write into the project ({e}); saving to the plugin directory instead."
                        ),
                    ),
                }
            } else {
                return Ok(());
            }
        }

        let dir = match host::fs::plugin_dir() {
            Ok(d) => d,
            Err(e) => {
                host::notify(NotificationLevel::Error, "S3 Browser", &e.to_string());
                return Ok(());
            }
        };
        let path = format!("{dir}/{name}");
        if host::fs::stat(&path).is_ok() {
            let ok = host::confirm(
                "Overwrite file?",
                &format!("{path} already exists. Overwrite it?"),
            )?;
            if !ok {
                return Ok(());
            }
        }
        if let Err(e) = host::fs::write_bytes(&path, &bytes) {
            host::notify(
                NotificationLevel::Error,
                "S3 Browser",
                &format!("Could not save {path}: {e}"),
            );
            return Ok(());
        }
        let _ = host::open_editor(&path, None);
        self.last_download = Some(path.clone());
        notify_downloaded(&key, &path);
        Ok(())
    }

    fn open_download_dir(&mut self) -> Result<(), Error> {
        let Some(path) = self.last_download.clone() else {
            host::notify(
                NotificationLevel::Warning,
                "S3 Browser",
                "Nothing was downloaded yet.",
            );
            return Ok(());
        };
        let dir = path
            .rsplit_once('/')
            .map(|(d, _)| d.to_owned())
            .unwrap_or(path);
        let program = match self.detect_os() {
            Os::Mac => "open",
            Os::Linux => "xdg-open",
            Os::Windows => "explorer",
        };
        match host::run_process(program, &[dir], None) {
            Ok(_) => Ok(()),
            Err(e) => {
                host::notify(
                    NotificationLevel::Error,
                    "S3 Browser",
                    &format!("Could not open the folder: {e}"),
                );
                Ok(())
            }
        }
    }

    fn detect_os(&mut self) -> Os {
        if let Some(os) = self.os {
            return os;
        }
        let os = detect_os_once();
        self.os = Some(os);
        os
    }

    fn do_delete(&mut self, id: Option<&str>) -> Result<(), Error> {
        let cfg = self.config();
        let Some(node) = id.and_then(Node::parse) else {
            host::notify(
                NotificationLevel::Warning,
                "S3 Browser",
                "Select a bucket or object to delete.",
            );
            return Ok(());
        };
        match node {
            Node::Object { bucket, key } => {
                let ok = host::confirm(
                    "Delete object",
                    &format!("Delete {bucket}/{key}? This cannot be undone."),
                )?;
                if !ok {
                    return Ok(());
                }
                match s3::delete_object(&cfg, &bucket, &key) {
                    Ok(()) => {
                        host::notify(
                            NotificationLevel::Info,
                            "S3 Browser",
                            &format!("Deleted {bucket}/{key}."),
                        );
                        self.invalidate_bucket(&bucket);
                        host::refresh_view(VIEW);
                    }
                    Err(e) => host::notify(NotificationLevel::Error, "S3 Browser", &e.to_string()),
                }
            }
            Node::Bucket(bucket) => {
                let ok = host::confirm(
                    "Delete bucket",
                    &format!("Delete bucket {bucket}? It must be empty. This cannot be undone."),
                )?;
                if !ok {
                    return Ok(());
                }
                match s3::delete_bucket(&cfg, &bucket) {
                    Ok(()) => {
                        host::notify(
                            NotificationLevel::Info,
                            "S3 Browser",
                            &format!("Bucket {bucket} deleted."),
                        );
                        self.do_refresh();
                    }
                    Err(e) => host::notify(NotificationLevel::Error, "S3 Browser", &e.to_string()),
                }
            }
            Node::Folder { .. } => {
                host::notify(
                    NotificationLevel::Warning,
                    "S3 Browser",
                    "Folders are not real objects; delete the objects inside instead.",
                );
            }
        }
        Ok(())
    }

    /// Drops the cached listings of a bucket so the next render re-fetches them.
    fn invalidate_bucket(&mut self, bucket: &str) {
        let bucket_key = format!("b:{bucket}");
        let folder_prefix = format!("f:{bucket}:");
        self.listings
            .retain(|k, _| k != &bucket_key && !k.starts_with(&folder_prefix));
    }

    fn activate_node(&mut self, id: &str, ctx: &Invocation) {
        match Node::parse(id) {
            Some(Node::Bucket(_)) | Some(Node::Folder { .. }) => {
                self.expanded.insert(id.to_owned());
                self.selected = Some(id.to_owned());
                self.ensure_listing(id);
                host::refresh_view(VIEW);
            }
            Some(Node::Object { .. }) => {
                if let Err(e) = self.do_download(Some(id), ctx) {
                    host::notify(NotificationLevel::Error, "S3 Browser", &e.to_string());
                }
            }
            None => {}
        }
    }

    fn button(&mut self, id: &str, ctx: &Invocation) {
        let selected = self.selected.clone();
        let result = match id {
            "refresh" => {
                self.do_refresh();
                Ok(())
            }
            "create-bucket" => self.do_create_bucket(),
            "upload" => self.do_upload(selected.as_deref()),
            "download" => self.do_download(selected.as_deref(), ctx),
            "delete" => self.do_delete(selected.as_deref()),
            _ => Ok(()),
        };
        if let Err(e) = result {
            host::notify(NotificationLevel::Error, "S3 Browser", &e.to_string());
        }
    }
}

impl Plugin for S3Browser {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
        let _ = host::subscribe(EventKind::SettingsChanged);
        host::log(LogLevel::Info, "S3 Browser: active");
        Ok(())
    }

    fn handle_events(&mut self, events: &[Event], _ctx: &Invocation) {
        let changed = events
            .iter()
            .any(|e| matches!(e, Event::Other { kind, .. } if kind == "settings-changed"));
        if changed {
            self.invalidate();
            host::refresh_view(VIEW);
        }
    }

    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        let target: Option<String> = arg.map(str::to_owned).or_else(|| self.selected.clone());
        match id {
            "refresh" => {
                self.do_refresh();
                Ok(None)
            }
            "create-bucket" => {
                self.do_create_bucket()?;
                Ok(None)
            }
            "upload" => {
                self.do_upload(target.as_deref())?;
                Ok(None)
            }
            "download" => {
                self.do_download(target.as_deref(), ctx)?;
                Ok(None)
            }
            "delete" => {
                self.do_delete(target.as_deref())?;
                Ok(None)
            }
            "open-dir" => {
                self.open_download_dir()?;
                Ok(None)
            }
            _ => Err(Error::NotFound(format!("command {id}"))),
        }
    }
}

impl Views for S3Browser {
    fn render(
        &mut self,
        view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        if view != VIEW {
            return Err(Error::NotFound(view.into()));
        }
        Ok(self.render_view())
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view != VIEW {
            return Err(Error::NotFound(view.into()));
        }
        match event {
            ViewEvent::Expand(id) => {
                self.expanded.insert(id.clone());
                self.selected = Some(id.clone());
                self.ensure_listing(&id);
                host::refresh_view(VIEW);
            }
            ViewEvent::Collapse(id) => {
                self.expanded.remove(&id);
                self.selected = Some(id.clone());
                host::refresh_view(VIEW);
            }
            ViewEvent::Select(id) => self.selected = Some(id),
            ViewEvent::Activate(id) => self.activate_node(&id, ctx),
            ViewEvent::Button(id) => self.button(&id, ctx),
            _ => {}
        }
        Ok(())
    }
}

fn notify_downloaded(key: &str, path: &str) {
    let message = format!("Downloaded {key} to {path}");
    let actions = [NotificationAction::new("Open folder", "open-dir")];
    if host::notify_with_actions(NotificationLevel::Info, "S3 Browser", &message, &actions).is_err()
    {
        host::notify(NotificationLevel::Info, "S3 Browser", &message);
    }
}

/// Detects the host OS. The sandbox exposes no OS/environment info, so this
/// runs `uname -s` (macOS/Linux) and falls back to the path separator.
fn detect_os_once() -> Os {
    if let Ok(out) = host::run_process("uname", &["-s".to_owned()], None) {
        let s = out.stdout.trim().to_ascii_lowercase();
        if s.contains("darwin") {
            return Os::Mac;
        }
        if s.contains("linux") {
            return Os::Linux;
        }
        if s.contains("mingw")
            || s.contains("msys")
            || s.contains("cygwin")
            || s.contains("windows")
        {
            return Os::Windows;
        }
    }
    // Fallback: Windows absolute paths use backslashes.
    if let Ok(dir) = host::fs::plugin_dir()
        && dir.contains('\\')
    {
        return Os::Windows;
    }
    Os::Mac
}

fn parent_prefix(key: &str) -> String {
    match key.rfind('/') {
        Some(i) => key[..=i].to_owned(),
        None => String::new(),
    }
}

fn short_date(iso: &str) -> &str {
    iso.split('T').next().unwrap_or(iso)
}

fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.1} GB", b / GB)
    }
}

register_plugin!(S3Browser, views);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_node_ids() {
        assert!(matches!(Node::parse("b:photos"), Some(Node::Bucket(b)) if b == "photos"));
        assert!(
            matches!(Node::parse("f:photos:2024/"), Some(Node::Folder { bucket, prefix }) if bucket == "photos" && prefix == "2024/")
        );
        // A key may contain `:`.
        assert!(
            matches!(Node::parse("o:photos:a:b:c.txt"), Some(Node::Object { bucket, key }) if bucket == "photos" && key == "a:b:c.txt")
        );
        assert!(Node::parse("weird").is_none());
    }

    #[test]
    fn parent_prefix_splits_objects() {
        assert_eq!(parent_prefix("c.txt"), "");
        assert_eq!(parent_prefix("a/b/c.txt"), "a/b/");
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2.0 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }
}
