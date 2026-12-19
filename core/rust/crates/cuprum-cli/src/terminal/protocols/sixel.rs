//! DEC Sixel graphics backend delegating PNG->Sixel conversion to maintained `img2sixel`.

use super::{fit_icon_cells, write_graphic_with_brand};
use crate::terminal::identity::TerminalSize;
use crate::terminal::CUPRUM_ICON_PNG;
use std::io::{ErrorKind, Write};
use std::process::{Command, Stdio};

const MAX_SIXEL_BYTES: usize = 512 * 1024;

fn resolve_img2sixel() -> Option<String> {
    if std::env::var("CUPRUM_DISABLE_SIXEL_BIN").as_deref() == Ok("1") {
        return None;
    }
    if let Ok(explicit) = std::env::var("CUPRUM_IMG2SIXEL_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() && std::path::Path::new(trimmed).exists() {
            return Some(trimmed.to_string());
        }
    }
    Some("img2sixel".to_string())
}

pub fn render_sixel_logo_for_size<W: Write>(
    out: &mut W,
    size: TerminalSize,
    version: &str,
) -> std::io::Result<()> {
    let bin = resolve_img2sixel()
        .ok_or_else(|| std::io::Error::new(ErrorKind::NotFound, "img2sixel unavailable"))?;
    let (display_cols, display_rows) = fit_icon_cells(size.cols, size.rows, CUPRUM_ICON_PNG)
        .ok_or_else(|| {
            std::io::Error::new(ErrorKind::InvalidData, "invalid embedded Cuprum PNG")
        })?;
    let cell_w = usize::from(size.cell_px_width.unwrap_or(6).clamp(4, 10));
    let target_px_width = (display_cols * cell_w).clamp(48, 128).to_string();

    let mut child = Command::new(&bin)
        .args(["-w", &target_px_width, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(CUPRUM_ICON_PNG)?;
    }

    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "img2sixel exited with status {}",
            output.status
        )));
    }
    if output.stdout.len() > MAX_SIXEL_BYTES || !output.stdout.starts_with(b"\x1bP") {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "invalid or oversized Sixel output",
        ));
    }

    write_graphic_with_brand(out, size.cols, display_cols, display_rows, version, |w| {
        w.write_all(&output.stdout)
    })
}
