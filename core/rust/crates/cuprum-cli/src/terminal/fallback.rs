//! Responsive ANSI/Unicode and plain ASCII fallback banners.

pub fn format_fallback_banner_for_width(
    version: &str,
    use_color: bool,
    unicode: bool,
    cols: u16,
) -> String {
    let width = usize::from(cols.max(20));

    if width < 40 {
        return if use_color && unicode {
            format!("\x1b[1;38;2;228;127;62m◈ cuprum\x1b[0m v{version}")
        } else {
            format!("[Cuprum] v{version}")
        };
    }

    if width < 58 {
        let inner = width.saturating_sub(2).clamp(32, 56);
        let label = format!("cuprum v{version}");
        let pad = inner.saturating_sub(label.chars().count() + 4);
        if use_color && unicode {
            let line = "─".repeat(inner);
            return format!(
                "\x1b[38;2;228;127;62m╭{line}╮\x1b[0m\n\
                 \x1b[38;2;228;127;62m│\x1b[0m \x1b[1;38;2;228;127;62m◈\x1b[0m {label}{} \x1b[38;2;228;127;62m│\x1b[0m\n\
                 \x1b[38;2;228;127;62m╰{line}╯\x1b[0m",
                " ".repeat(pad.saturating_sub(1))
            );
        }
        let line = "-".repeat(inner);
        let text = format!("[Cuprum] v{version}");
        let ascii_pad = inner.saturating_sub(text.chars().count() + 2);
        return format!(
            "+{line}+\n\
             | {text}{} |\n\
             +{line}+",
            " ".repeat(ascii_pad)
        );
    }

    if use_color && unicode {
        let plain_content = format!("* CUPRUM Electronics Workstation Platform  v{version}");
        let inner = plain_content.chars().count().max(54) + 2;
        let line = "─".repeat(inner);
        let pad = inner.saturating_sub(plain_content.chars().count() + 2);
        format!(
            "\x1b[38;2;228;127;62m╭{line}╮\x1b[0m\n\
             \x1b[38;2;228;127;62m│\x1b[0m \x1b[1;38;2;228;127;62m◈ CUPRUM\x1b[0m \x1b[38;2;140;210;210mElectronics Workstation Platform\x1b[0m  v{version}{} \x1b[38;2;228;127;62m│\x1b[0m\n\
             \x1b[38;2;228;127;62m╰{line}╯\x1b[0m",
            " ".repeat(pad)
        )
    } else if use_color {
        let plain_content = format!("[Cuprum] Electronics Workstation Platform  v{version}");
        let inner = plain_content.chars().count().max(54) + 2;
        let line = "-".repeat(inner);
        let pad = inner.saturating_sub(plain_content.chars().count() + 2);
        format!(
            "\x1b[38;2;228;127;62m+{line}+\x1b[0m\n\
             \x1b[38;2;228;127;62m|\x1b[0m \x1b[1;38;2;228;127;62m[Cuprum]\x1b[0m Electronics Workstation Platform  v{version}{} \x1b[38;2;228;127;62m|\x1b[0m\n\
             \x1b[38;2;228;127;62m+{line}+\x1b[0m",
            " ".repeat(pad)
        )
    } else {
        let plain_content = format!("[Cuprum] Electronics Workstation Platform  v{version}");
        let inner = plain_content.chars().count().max(54) + 2;
        let line = "-".repeat(inner);
        let pad = inner.saturating_sub(plain_content.chars().count() + 2);
        format!(
            "+{line}+\n\
             | {plain_content}{} |\n\
             +{line}+",
            " ".repeat(pad)
        )
    }
}
