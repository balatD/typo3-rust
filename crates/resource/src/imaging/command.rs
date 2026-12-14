//! The parts of `CommandUtility` image processing uses (`imageMagickCommand()`, `exec()`,
//! `escapeShellArgument()`) and `ImageMagickFile`, the file arguments of ImageMagick and
//! GraphicsMagick commands.
//!
//! Command lines are built with the paths TYPO3 sees; [`exec`] maps the file arguments to the
//! real paths of `Environment::mounts` and the binary path to `Graphics::host_binary_path` before
//! it runs the command through `/bin/sh -c` like Symfony's `Process::fromShellCommandline()`.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use typo3_php::standard::pathinfo;

use crate::config::Graphics;
use crate::{Error, Fal, class};

/// `escapeshellarg()` (`CommandUtility::escapeShellArgument()`).
pub fn escape_shell_argument(input: &str) -> String {
    format!("'{}'", input.replace('\'', "'\\''"))
}

/// `CommandUtility::imageMagickCommand($command, $parameters, $path)`.
pub fn image_magick_command(
    graphics: &Graphics,
    command: &str,
    parameters: &str,
    path: &str,
) -> String {
    let path = if path.is_empty() {
        graphics.processor_path.as_str()
    } else {
        path
    };
    let command = if command == "combine" {
        "composite"
    } else {
        command
    };
    let binary = if graphics.processor == "GraphicsMagick" {
        format!(
            "{} {}",
            escape_shell_argument(&format!("{path}gm")),
            escape_shell_argument(command)
        )
    } else {
        escape_shell_argument(&format!("{path}{command}"))
    };
    let mut parameters = parameters.to_string();
    if !parameters.is_empty() && command != "identify" {
        let strip_command = strip_color_profile_command(graphics);
        if graphics.processor_strip_color_profile_by_default
            && !strip_command.is_empty()
            && parameters != "-version"
            && !parameters.contains(&strip_command)
            && !parameters.contains("###SkipStripProfile###")
        {
            parameters = format!("{strip_command} {parameters}");
        } else {
            parameters = parameters.replace("###SkipStripProfile###", "");
        }
        parameters = format!("-background none {parameters}");
    }
    if !parameters.is_empty() && command == "convert" {
        parameters = format!("-auto-orient {parameters}");
    }
    if command != "identify"
        && !graphics.processor_interlace.is_empty()
        && graphics.processor_interlace != "0"
    {
        parameters = format!(
            "-interlace {} {parameters}",
            escape_shell_argument(&graphics.processor_interlace)
        );
    }
    if command == "composite" {
        let mut parts = unquote_filenames(&parameters);
        let count = parts.len();
        if count > 5 {
            parts.swap(count - 3, count - 4);
        }
        return format!("{binary} {}", parts.join(" "));
    }
    format!("{binary} {parameters}")
}

/// `processor_stripColorProfileCommand` or the escaped `processor_stripColorProfileParameters`.
pub fn strip_color_profile_command(graphics: &Graphics) -> String {
    match &graphics.processor_strip_color_profile_command {
        Some(command) => command.clone(),
        None => graphics
            .processor_strip_color_profile_parameters
            .iter()
            .map(|parameter| escape_shell_argument(parameter))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn php_trim(value: &str) -> &str {
    value.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `CommandUtility::unQuoteFilenames()`: the parameters split at spaces, quoted file names kept
/// together.
pub fn unquote_filenames(parameters: &str) -> Vec<String> {
    let mut parts: Vec<Option<String>> = php_trim(parameters)
        .split(' ')
        .map(|part| Some(part.to_string()))
        .collect();
    let original: Vec<String> = parts
        .iter()
        .map(|part| part.clone().unwrap_or_default())
        .collect();
    let mut quote_active: Option<usize> = None;
    for (index, value) in original.iter().enumerate() {
        if let Some(active) = quote_active {
            let joined = format!("{} {value}", parts[active].clone().unwrap_or_default());
            parts[index] = None;
            let first = joined.as_bytes().first().copied();
            parts[active] = Some(joined);
            if value.as_bytes().last().copied() == first && !value.is_empty() {
                quote_active = None;
            }
        } else if matches!(php_trim(value), "" | "0") {
            parts[index] = None;
        } else if (value.starts_with('"') || value.starts_with('\''))
            && value.as_bytes().last() != value.as_bytes().first()
        {
            quote_active = Some(index);
        }
    }
    parts.into_iter().flatten().collect()
}

/// What `CommandUtility::exec()` returns and fills in.
#[derive(Debug, Clone, Default)]
pub struct ExecResult {
    /// The return value: the last line of the output, `None` where PHP returns `false`.
    pub last_line: Option<String>,
    /// `$output`: the lines of the output.
    pub output: Vec<String>,
    /// `$returnValue`: the exit code.
    pub status: i32,
}

/// `CommandUtility::exec($command, $output, $returnValue)` with the timeout of 60 seconds.
pub fn exec(fal: &Fal, command: &str) -> ExecResult {
    let host_command = host_command_line(fal, command);
    let child = Command::new("/bin/sh")
        .arg("-c")
        .arg(&host_command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return ExecResult {
            last_line: None,
            output: Vec::new(),
            status: 0,
        };
    };
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let reader = std::thread::spawn(move || {
        let mut data = Vec::new();
        let _ = stdout.read_to_end(&mut data);
        data
    });
    let error_reader = std::thread::spawn(move || {
        let mut data = Vec::new();
        let _ = stderr.read_to_end(&mut data);
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if start.elapsed() > Duration::from_secs(60) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break None,
        }
    };
    let data = reader.join().unwrap_or_default();
    let _ = error_reader.join();
    let Some(status) = status else {
        return ExecResult {
            last_line: None,
            output: Vec::new(),
            status: 0,
        };
    };
    let mut output = String::from_utf8_lossy(&data).into_owned();
    if output.ends_with('\n') {
        output.pop();
    }
    let lines = output.split('\n').map(str::to_string).collect();
    let last = match output.rfind('\n') {
        Some(position) => &output[position..],
        None => output.as_str(),
    };
    ExecResult {
        last_line: Some(
            last.trim_end_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
                .to_string(),
        ),
        output: lines,
        status: status.code().unwrap_or(-1),
    }
}

/// The command line as the host runs it: the binaries of `Graphics::host_binary_path` instead of
/// `processor_path`, and the real paths of the mounted file arguments.
pub fn host_command_line(fal: &Fal, command: &str) -> String {
    let graphics = &fal.configuration.graphics;
    let mut words = split_words(command);
    if let Some(host_path) = &graphics.host_binary_path
        && let Some(first) = words.first_mut()
        && let Some(binary) = first.unquoted.as_deref()
        && let Some(name) = binary.strip_prefix(graphics.processor_path.as_str())
    {
        let replaced = escape_shell_argument(&format!("{host_path}{name}"));
        first.raw = replaced;
        first.unquoted = None;
    }
    for word in words.iter_mut().skip(1) {
        let Some(unquoted) = word.unquoted.as_deref() else {
            continue;
        };
        let (prefix, path) = split_format_prefix(unquoted);
        if !path.starts_with('/') {
            continue;
        }
        let mounted = fal
            .environment
            .mounts
            .iter()
            .any(|(mount, _)| path.starts_with(mount.as_str()));
        if !mounted {
            continue;
        }
        let real = fal.fs().real(path);
        word.raw = escape_shell_argument(&format!("{prefix}{}", real.display()));
    }
    words
        .iter()
        .map(|word| format!("{}{}", word.separator, word.raw))
        .collect()
}

/// `png:` and similar format prefixes of ImageMagick file arguments.
fn split_format_prefix(argument: &str) -> (&str, &str) {
    if let Some(position) = argument.find(':') {
        let prefix = &argument[..position];
        if !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return (&argument[..=position], &argument[position + 1..]);
        }
    }
    ("", argument)
}

struct Word {
    separator: String,
    raw: String,
    /// The value of a word made of single quoted parts and escaped quotes only.
    unquoted: Option<String>,
}

/// Shell words of a command line built with `escapeshellarg()`.
fn split_words(command: &str) -> Vec<Word> {
    let bytes = command.as_bytes();
    let mut words = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        while at < bytes.len() && bytes[at] == b' ' {
            at += 1;
        }
        let separator = command[start..at].to_string();
        if at == bytes.len() {
            words.push(Word {
                separator,
                raw: String::new(),
                unquoted: None,
            });
            break;
        }
        let word_start = at;
        let mut unquoted = Some(String::new());
        while at < bytes.len() && bytes[at] != b' ' {
            if bytes[at] == b'\'' {
                let end = command[at + 1..]
                    .find('\'')
                    .map_or(bytes.len(), |end| at + 1 + end);
                if let Some(value) = unquoted.as_mut() {
                    value.push_str(&command[(at + 1).min(end)..end]);
                }
                at = (end + 1).min(bytes.len());
            } else if bytes[at] == b'\\' && bytes.get(at + 1) == Some(&b'\'') {
                if let Some(value) = unquoted.as_mut() {
                    value.push('\'');
                }
                at += 2;
            } else {
                unquoted = None;
                at += 1;
            }
        }
        let raw = command[word_start..at].to_string();
        if !raw.starts_with('\'') {
            unquoted = None;
        }
        words.push(Word {
            separator,
            raw,
            unquoted,
        });
    }
    words
}

/// `ImageMagickFile::fromFilePath($filePath, $frame)`: the escaped file argument with the format
/// prefix (`png:/path/file.png[0]`); `UnsupportedFileException` for formats that are not allowed.
pub fn image_magick_file(fal: &Fal, file_path: &str, frame: Option<i64>) -> Result<String, Error> {
    const ALLOWED: [&str; 13] = [
        "png", "jpg", "jpeg", "gif", "webp", "tif", "tiff", "bmp", "pcx", "tga", "ico", "avif",
        "miff",
    ];
    const DENIED: [&str; 13] = [
        "epi", "eps", "eps2", "eps3", "epsf", "epsi", "ept", "ept2", "ept3", "msl", "ps", "ps2",
        "ps3",
    ];
    const MIME_TYPE_EXTENSIONS: [(&str, &str); 11] = [
        ("image/png", "png"),
        ("image/jpeg", "jpg"),
        ("image/gif", "gif"),
        ("image/heic", "heic"),
        ("image/heif", "heif"),
        ("image/webp", "webp"),
        ("image/avif", "avif"),
        ("image/svg", "svg"),
        ("image/svg+xml", "svg"),
        ("image/tiff", "tif"),
        ("application/pdf", "pdf"),
    ];
    let file_exists = fal.fs().file_exists(file_path);
    let file_extension = pathinfo(file_path).extension.unwrap_or_default();
    let mut mime_type = None;
    let mut mime_extensions = Vec::new();
    if file_exists {
        mime_type =
            crate::mime::file_info_mime_type(fal, file_path, "")?.filter(|mime| !mime.is_empty());
        mime_extensions = mime_extensions_of(fal, file_path, mime_type.as_deref())?;
    }
    let lower_extension = file_extension.to_ascii_lowercase();
    let mapped = mime_type
        .as_deref()
        .and_then(|mime| {
            MIME_TYPE_EXTENSIONS
                .iter()
                .find(|(known, _)| *known == mime)
        })
        .map(|(_, extension)| extension.to_string());
    let configured_mime = |mime: &Option<String>| {
        mime.as_ref().is_some_and(|mime| {
            fal.configuration
                .file_extension_to_mime_type
                .iter()
                .any(|(_, configured)| configured == mime)
        })
    };
    let prefix = if mapped.is_some() {
        mapped
    } else if let Some(first) = mime_extensions.first()
        && mime_type
            .as_deref()
            .is_some_and(|mime| mime.starts_with("image/"))
        && (ALLOWED.contains(&first.to_ascii_lowercase().as_str()) || configured_mime(&mime_type))
    {
        Some(first.clone())
    } else if ALLOWED.contains(&lower_extension.as_str()) {
        Some(lower_extension)
    } else {
        None
    };
    match prefix {
        Some(prefix) if !DENIED.contains(&prefix.to_ascii_lowercase().as_str()) => {
            let frame = frame.map_or_else(String::new, |frame| format!("[{frame}]"));
            Ok(escape_shell_argument(&format!(
                "{prefix}:{file_path}{frame}"
            )))
        }
        _ => Err(Error::exception(
            class::UNSUPPORTED_FILE,
            1550060977,
            format!(
                "Unsupported file {} ({})",
                typo3_php::standard::basename(file_path),
                mime_type.as_deref().unwrap_or("unknown")
            ),
        )),
    }
}

/// `FileInfo::getMimeExtensions()`: the configured extensions of the MIME type, else the
/// extensions libmagic knows for it (`FILEINFO_EXTENSION`).
fn mime_extensions_of(
    fal: &Fal,
    file_path: &str,
    mime_type: Option<&str>,
) -> Result<Vec<String>, Error> {
    if !fal.fs().is_file(file_path) {
        return Ok(Vec::new());
    }
    let Some(mime_type) = mime_type else {
        return Ok(Vec::new());
    };
    let configured: Vec<String> = fal
        .configuration
        .file_extension_to_mime_type
        .iter()
        .filter(|(_, mime)| mime == mime_type)
        .map(|(extension, _)| extension.clone())
        .collect();
    if !configured.is_empty() {
        return Ok(configured);
    }
    let extensions: &[&str] = match mime_type {
        "image/png" => &["png"],
        "image/jpeg" => &["jpeg", "jpg", "jpe", "jfif"],
        "image/gif" => &["gif"],
        "image/webp" => &["webp"],
        "image/bmp" | "image/x-ms-bmp" => &["bmp"],
        "image/x-miff" => &["miff", "mif"],
        "image/tiff" => &["tif", "tiff"],
        "image/svg+xml" => &[],
        "application/x-empty" | "application/octet-stream" | "text/plain" | "inode/x-empty" => &[],
        other if !other.starts_with("image/") => &[],
        other => {
            return Err(Error::unsupported(format!(
                "the file extensions libmagic knows for {other} (FILEINFO_EXTENSION)"
            )));
        }
    };
    Ok(extensions
        .iter()
        .map(|extension| extension.to_string())
        .collect())
}
