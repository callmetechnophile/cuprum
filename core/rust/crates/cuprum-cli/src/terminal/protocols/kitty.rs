//! Kitty Graphics Protocol PNG transmission backend.

use super::{base64_encode, fit_icon_cells, write_graphic_with_brand};
use crate::terminal::identity::TerminalSize;
use crate::terminal::CUPRUM_ICON_PNG;
use std::io::{ErrorKind, Write};

pub fn render_kitty_logo_for_size<W: Write>(
    out: &mut W,
    size: TerminalSize,
    version: &str,
) -> std::io::Result<()> {
    let (display_cols, display_rows) = fit_icon_cells(size.cols, size.rows, CUPRUM_ICON_PNG)
        .ok_or_else(|| {
            std::io::Error::new(ErrorKind::InvalidData, "invalid embedded Cuprum PNG")
        })?;
    let encoded = base64_encode(CUPRUM_ICON_PNG);
    write_graphic_with_brand(out, size.cols, display_cols, display_rows, version, |w| {
        let chunks: Vec<&[u8]> = encoded.as_bytes().chunks(4096).collect();
        for (index, chunk) in chunks.iter().enumerate() {
            let more = if index + 1 < chunks.len() { 1 } else { 0 };
            if index == 0 {
                write!(
                    w,
                    "\x1b_Ga=T,f=100,c={},r={},q=2,m={};",
                    display_cols, display_rows, more
                )?;
            } else {
                write!(w, "\x1b_Gm={};", more)?;
            }
            w.write_all(chunk)?;
            w.write_all(b"\x1b\\")?;
        }
        Ok(())
    })
}
