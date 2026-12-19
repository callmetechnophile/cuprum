//! Terminal graphics protocol backends (Kitty, iTerm2, Sixel).

pub mod iterm2;
pub mod kitty;
pub mod sixel;

pub fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (a << 16) | (b << 8) | c;
        output.push(TABLE[((value >> 18) & 63) as usize] as char);
        output.push(TABLE[((value >> 12) & 63) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

/// Compute icon cell columns and rows preserving aspect ratio without overflowing `term_cols`.
pub fn fit_icon_cells(term_cols: u16, term_rows: u16, png: &[u8]) -> Option<(usize, usize)> {
    let (width, height) = png_dimensions(png)?;
    let aspect = (width as f64) / (height as f64);
    let avail_cols = usize::from(term_cols).saturating_sub(2).max(2);
    let max_cols = if aspect <= 2.0 { 16 } else { 32 };
    let display_cols = avail_cols.min(max_cols);
    let max_rows = usize::from(term_rows).saturating_sub(8).clamp(2, 10);
    let display_rows = ((display_cols as f64) / (aspect * 2.0))
        .round()
        .clamp(1.0, max_rows as f64) as usize;
    Some((display_cols, display_rows))
}

/// Emit an inline graphic alongside a responsive `cuprum` title block without scrolling overlap.
pub fn write_graphic_with_brand<W: std::io::Write, F>(
    out: &mut W,
    cols: u16,
    display_cols: usize,
    display_rows: usize,
    version: &str,
    emit_image: F,
) -> std::io::Result<()>
where
    F: FnOnce(&mut W) -> std::io::Result<()>,
{
    let side_by_side = usize::from(cols) >= display_cols + 41 && display_rows >= 3;
    if side_by_side {
        let reserve = display_rows + 1;
        for _ in 0..reserve {
            writeln!(out)?;
        }
        // Return to top of reserved band, save cursor (DECSC), draw graphic, then restore.
        write!(out, "\x1b[{reserve}A\r\x1b7")?;
        emit_image(out)?;
        let label_col = display_cols + 5;
        let top_offset = (display_rows / 2).saturating_sub(1).max(1);
        write!(out, "\x1b8\x1b[{top_offset}B\x1b[{label_col}G")?;
        write!(
            out,
            "\x1b[1;38;2;228;127;62m◈ cuprum\x1b[0m  \x1b[38;5;250mv{version}\x1b[0m"
        )?;
        write!(out, "\x1b[1B\x1b[{label_col}G")?;
        write!(
            out,
            "\x1b[38;2;140;210;210mElectronics Workstation Platform\x1b[0m"
        )?;
        write!(out, "\x1b8\x1b[{reserve}B\r")?;
        out.flush()
    } else {
        emit_image(out)?;
        writeln!(out)?;
        writeln!(out, "\x1b[1;38;2;228;127;62m◈ cuprum\x1b[0m v{version}")?;
        out.flush()
    }
}
