use std::path::Path;
use std::path::PathBuf;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

/// The destination of a save operation.
#[derive(Clone)]
pub(crate) enum SaveDestination {
    /// The user's Downloads directory, with a unique file name.
    Downloads,
    /// The file chosen by the user in a save dialog.
    File(gio::File),
}

impl SaveDestination {
    pub(crate) fn is_downloads(&self) -> bool {
        matches!(self, Self::Downloads)
    }
}

/// Saves the file at `source_path` to the given destination, using
/// `file_name` as the file name when saving to Downloads.
pub(crate) async fn save_file(
    source_path: &str,
    file_name: &str,
    destination: SaveDestination,
) -> Result<(), String> {
    match destination {
        SaveDestination::Downloads => {
            let downloads_dir = downloads_dir();
            let file_name = file_name.to_string();
            let dest_path = gio::spawn_blocking(move || {
                std::fs::create_dir_all(&downloads_dir)?;
                Ok::<_, std::io::Error>(unique_file_path(&downloads_dir, &file_name))
            })
            .await
            .unwrap()
            .map_err(|error| error.to_string())?;

            let source = gio::File::for_path(source_path);
            let destination = gio::File::for_path(&dest_path);
            copy_file(source, destination, gio::FileCopyFlags::NONE)
                .await
                .map_err(|error| error.to_string())
        }
        SaveDestination::File(destination) => copy_file_contents(source_path, &destination)
            .await
            .map_err(|error| error.to_string()),
    }
}

/// Returns the user's Downloads directory.
fn downloads_dir() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Downloads)
        .unwrap_or_else(|| glib::home_dir().join("Downloads"))
}

/// Returns a path in `dir` for a file named `file_name`, adding a numeric
/// suffix if a file with that name already exists.
fn unique_file_path(dir: &Path, file_name: &str) -> PathBuf {
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file_name);
    let extension = path.extension().and_then(|extension| extension.to_str());

    let mut counter = 0;
    loop {
        let name = if counter == 0 {
            file_name.to_string()
        } else {
            match extension {
                Some(extension) => format!("{stem} ({counter}).{extension}"),
                None => format!("{stem} ({counter})"),
            }
        };
        let candidate = dir.join(name);

        if !candidate.exists() {
            return candidate;
        }

        counter += 1;
    }
}

/// Copies a file with the given flags.
async fn copy_file(
    source: gio::File,
    destination: gio::File,
    flags: gio::FileCopyFlags,
) -> Result<(), glib::Error> {
    let (future, _progress) = source.copy_future(&destination, flags, glib::Priority::DEFAULT);
    future.await
}

/// Replaces the contents of the destination file with the contents of the
/// source file.
///
/// Unlike `g_file_copy()`, this writes through the destination file instead
/// of replacing it, which works with files created by the document portal.
async fn copy_file_contents(
    source_path: &str,
    destination: &gio::File,
) -> Result<(), glib::Error> {
    let source = gio::File::for_path(source_path);
    let source_stream = source.read_future(glib::Priority::DEFAULT).await?;
    let destination_stream = destination
        .replace_future(
            None,
            false,
            gio::FileCreateFlags::REPLACE_DESTINATION,
            glib::Priority::DEFAULT,
        )
        .await?;

    destination_stream
        .splice_future(
            &source_stream,
            gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET,
            glib::Priority::DEFAULT,
        )
        .await?;

    Ok(())
}
