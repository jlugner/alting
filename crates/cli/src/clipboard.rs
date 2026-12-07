use std::io::{self, Write};

pub fn osc52_clipboard(text: &str) -> String {
    format!("\u{1b}]52;c;{}\u{7}", base64_encode(text.as_bytes()))
}

pub fn write_osc52(text: &str) -> io::Result<()> {
    let mut out = io::stdout();
    out.write_all(osc52_clipboard(text).as_bytes())?;
    out.flush()
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut chunks = data.chunks_exact(3);
    for chunk in chunks.by_ref() {
        let value = u32::from_be_bytes([0, chunk[0], chunk[1], chunk[2]]);
        push_group(&mut out, TABLE, value, 4);
    }
    match *chunks.remainder() {
        [a] => {
            let value = u32::from_be_bytes([0, a, 0, 0]);
            push_group(&mut out, TABLE, value, 2);
            out.push('=');
            out.push('=');
        }
        [a, b] => {
            let value = u32::from_be_bytes([0, a, b, 0]);
            push_group(&mut out, TABLE, value, 3);
            out.push('=');
        }
        _ => {}
    }
    out
}

fn push_group(out: &mut String, table: &[u8; 64], value: u32, count: usize) {
    for index in 0..count {
        let shift = 18 - index * 6;
        let sextet = ((value >> shift) & 0x3f) as usize;
        out.push(table[sextet] as char);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc52_clipboard_is_the_base64_set_sequence() {
        assert_eq!(osc52_clipboard("hello"), "\u{1b}]52;c;aGVsbG8=\u{7}");
        assert_eq!(osc52_clipboard("a"), "\u{1b}]52;c;YQ==\u{7}");
        assert_eq!(osc52_clipboard("ab"), "\u{1b}]52;c;YWI=\u{7}");
        let url = "https://alting.example.com/join/alt_inv_xyz";
        let seq = osc52_clipboard(url);
        assert!(seq.starts_with("\u{1b}]52;c;"));
        assert!(seq.ends_with('\u{7}'));
        assert!(!seq[1..seq.len() - 1].contains(url));
    }
}
