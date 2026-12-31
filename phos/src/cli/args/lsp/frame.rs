use std::io::{self, Read, Write};

const MAX_HEADER: usize = 8 * 1024;
const MAX_BODY: usize = 1024 * 1024;

/// Content-Length framed stdio. A damaged frame cannot be reliably recovered.
pub(super) fn read(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Ungültiger LSP-Frame");
    let mut header = Vec::new();
    let mut byte = [0];
    loop {
        if input.read(&mut byte)? == 0 {
            return if header.is_empty() {
                Ok(None)
            } else {
                Err(invalid())
            };
        }
        header.push(byte[0]);
        if header.len() > MAX_HEADER {
            return Err(invalid());
        }
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let raw = std::str::from_utf8(&header[..header.len() - 4]).map_err(|_| invalid())?;
    if !raw.is_ascii() {
        return Err(invalid());
    }
    let mut length = None;
    for line in raw.split("\r\n") {
        let (key, value) = line.split_once(':').ok_or_else(invalid)?;
        if key.eq_ignore_ascii_case("Content-Length") {
            let value = value.trim();
            if length.is_some() || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            length = Some(value.parse::<usize>().map_err(|_| invalid())?);
        } else if !key.eq_ignore_ascii_case("Content-Type") {
            return Err(invalid());
        }
    }
    let length = length.filter(|n| *n <= MAX_BODY).ok_or_else(invalid)?;
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

pub(super) fn write(output: &mut impl Write, body: &str) -> io::Result<()> {
    if body.len() > MAX_BODY {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "LSP-Antwort zu groß",
        ));
    }
    write!(output, "Content-Length: {}\r\n\r\n", body.len())?;
    output.write_all(body.as_bytes())?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_frames_and_clean_eof() {
        let mut bytes = &b"Content-Length: 2\r\n\r\n{}Content-Length: 4\r\n\r\nnull"[..];
        assert_eq!(read(&mut bytes).unwrap(), Some(b"{}".to_vec()));
        assert_eq!(read(&mut bytes).unwrap(), Some(b"null".to_vec()));
        assert_eq!(read(&mut bytes).unwrap(), None);
        for bad in [
            &b"Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}"[..],
            &b"Content-Length: 1048577\r\n\r\n"[..],
            &b"Content-Length: -1\r\n\r\n"[..],
            &b"Content-Length: 2\r\n\r\n{"[..],
        ] {
            assert!(read(&mut &*bad).is_err());
        }
    }
}
