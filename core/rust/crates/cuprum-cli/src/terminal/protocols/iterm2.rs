//! iTerm2 Inline Image Protocol (`OSC 1337`) backend for WezTerm / iTerm2.

use super::{base64_encode, fit_icon_cells, write_graphic_with_brand};
use crate::terminal::identity::TerminalSize;
use crate::terminal::CUPRUM_ICON_PNG;
use std::io::{ErrorKind, Write};

pub fn render_iterm2_logo_for_size<W: Write>(
    out: &mut W,
    size: TerminalSize,
    version: &str,
) -> std::io::Result<()> {
    let (display_cols, display_rows) = fit_icon_cells(size.cols, size.rows, CUPRUM_ICON_PNG)
        .ok_or_else(|| {
            std::io::Error::new(ErrorKind::InvalidData, "invalid embedded Cuprum PNG")
        })?;
    let name_b64 = base64_encode(b"cuprum-icon.png");
    let img_b64 = base64_encode(CUPRUM_ICON_PNG);
    write_graphic_with_brand(out, size.cols, display_cols, display_rows, version, |w| {
        write!(
                w,
                "\x1b]1337;File=name={name_b64};size={};inline=1;width={display_cols};height={display_rows};preserveAspectRatio=1:{img_b64}\x07",
                CUPRUM_ICON_PNG.len()
            )
    })
}
