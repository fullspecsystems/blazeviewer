//! Words that more than one part of Blaze says.

/// "1,200": how many there are of something, as it's written for people, with commas between the thousands.
///
/// Whatever says how many files, photos, folders or pages there are goes through this, so that a menu doesn't say
/// "Rename 10000 Files" where the dialog it opens says "Rename 10,000 Files". What isn't a sentence stays as it is: the
/// number in a file's or folder's name, and the "(3/1204)" of a window's title, which the Mac reads apart.
/// "4.2 GB", as this system's own file manager counts: Finder by thousands, and the others by 1,024.
pub fn size(bytes: u64) -> String {
    let step = if cfg!(target_os = "macos") {
        1000.0
    } else {
        1024.0
    };
    let mut left = bytes as f64;
    if left < step {
        return if bytes == 1 {
            "1 byte".into()
        } else {
            format!("{bytes} bytes")
        };
    }
    for unit in ["KB", "MB", "GB", "TB"] {
        left /= step;
        // Rounded up it would say "1000 KB".
        if left < step - 0.5 || unit == "TB" {
            return match left < 10.0 && unit != "KB" {
                true => format!("{left:.1} {unit}"),
                false => format!("{left:.0} {unit}"),
            };
        }
    }
    unreachable!("the last unit takes them all")
}

pub fn number(n: usize) -> String {
    blaze_hud::hud::format_thousands(n as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_have_commas() {
        let said = [0, 7, 999, 1_000, 10_000, 123_456, 1_234_567].map(number);
        assert_eq!(
            said,
            ["0", "7", "999", "1,000", "10,000", "123,456", "1,234,567"]
        );
    }
}
