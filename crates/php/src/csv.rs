//! `fgetcsv()` and `fputcsv()` of `ext/standard/file.c`, on strings read like a stream.

/// `php_fgetcsv_lookup_trailing_spaces()`: the length without one trailing line ending.
fn without_line_end(s: &[u8]) -> usize {
    match s {
        [.., b'\r', b'\n'] => s.len() - 2,
        [.., b'\n' | b'\r'] => s.len() - 1,
        _ => s.len(),
    }
}

/// The lines `php_stream_get_line()` returns: up to and including each "\n".
fn lines(input: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in input.iter().enumerate() {
        if *byte == b'\n' {
            lines.push(&input[start..=index]);
            start = index + 1;
        }
    }
    if start < input.len() {
        lines.push(&input[start..]);
    }
    lines
}

/// All rows `while (($cells = fgetcsv($handle, 0, $delimiter, $enclosure, $escape)) !== false)`
/// reads from a stream with `input`. An empty line gives `[None]` (PHP's `[null]`); `escape`
/// `None` stands for the empty escape string.
pub fn fgetcsv_all(
    input: &[u8],
    delimiter: u8,
    enclosure: u8,
    escape: Option<u8>,
) -> Vec<Vec<Option<Vec<u8>>>> {
    let lines = lines(input);
    let mut rows = Vec::new();
    let mut next = 0;
    while next < lines.len() {
        let (row, consumed) = parse_row(&lines[next..], delimiter, enclosure, escape);
        next += consumed;
        rows.push(row);
    }
    rows
}

/// One `php_fgetcsv()` call; returns the fields and the number of lines it read.
fn parse_row(
    lines: &[&[u8]],
    delimiter: u8,
    enclosure: u8,
    escape: Option<u8>,
) -> (Vec<Option<Vec<u8>>>, usize) {
    let mut consumed = 1;
    let mut buf: &[u8] = lines[0];
    let mut limit = without_line_end(buf);
    let mut line_end: Vec<u8> = buf[limit..].to_vec();
    let mut values = Vec::new();
    let mut b = 0;
    let mut first = true;
    loop {
        let mut field: Vec<u8> = Vec::new();
        if b < limit {
            let mut t = b;
            while t < buf.len()
                && buf[t] != delimiter
                && matches!(buf[t], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
            {
                t += 1;
            }
            if t < limit && buf[t] == enclosure {
                b = t;
            }
        }
        if first && b == limit {
            return (vec![None], consumed);
        }
        first = false;
        let more;
        if b < limit && buf[b] == enclosure {
            b += 1;
            let mut hunk = b;
            let mut state = 0;
            loop {
                if b >= limit {
                    match state {
                        2 => {
                            field.extend_from_slice(&buf[hunk..b - 1]);
                            hunk = b;
                            break;
                        }
                        _ => {
                            field.extend_from_slice(&buf[hunk..b]);
                            field.extend_from_slice(&line_end);
                            // The enclosure continues on the next line.
                            match lines.get(consumed) {
                                Some(line) => {
                                    consumed += 1;
                                    buf = line;
                                    limit = without_line_end(buf);
                                    line_end = buf[limit..].to_vec();
                                    b = 0;
                                    hunk = 0;
                                    state = 0;
                                    continue;
                                }
                                None => {
                                    hunk = b;
                                    break;
                                }
                            }
                        }
                    }
                }
                match state {
                    1 => {
                        b += 1;
                        state = 0;
                    }
                    2 if buf[b] != enclosure => {
                        field.extend_from_slice(&buf[hunk..b - 1]);
                        hunk = b;
                        break;
                    }
                    2 => {
                        field.extend_from_slice(&buf[hunk..b]);
                        b += 1;
                        hunk = b;
                        state = 0;
                    }
                    _ => {
                        if buf[b] == enclosure {
                            state = 2;
                        } else if escape == Some(buf[b]) {
                            state = 1;
                        }
                        b += 1;
                    }
                }
            }
            while b < limit && buf[b] != delimiter {
                b += 1;
            }
            field.extend_from_slice(&buf[hunk..b]);
            more = b < limit;
            if more {
                b += 1;
            }
        } else {
            let hunk = b;
            while b < limit && buf[b] != delimiter {
                b += 1;
            }
            field.extend_from_slice(&buf[hunk..b]);
            field.truncate(without_line_end(&field));
            more = b < limit;
            if b < buf.len() && buf[b] == delimiter {
                b += 1;
            }
        }
        values.push(Some(field));
        if !more {
            return (values, consumed);
        }
    }
}

/// A field for [`fputcsv()`].
pub enum Cell {
    /// Enclosed only if it has to be.
    Plain(Vec<u8>),
    Enclosed(Vec<u8>),
}

/// `fputcsv()` without the line ending.
pub fn fputcsv(cells: &[Cell], delimiter: u8, enclosure: u8, escape: u8) -> Vec<u8> {
    let mut line = Vec::new();
    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            line.push(delimiter);
        }
        let special = [delimiter, enclosure, escape, b'\n', b'\r', b'\t', b' '];
        let text = match cell {
            Cell::Plain(text) if !text.iter().any(|byte| special.contains(byte)) => {
                line.extend_from_slice(text);
                continue;
            }
            Cell::Plain(text) | Cell::Enclosed(text) => text,
        };
        line.push(enclosure);
        let mut escaped = false;
        for byte in text {
            if *byte == escape {
                escaped = true;
            } else if !escaped && *byte == enclosure {
                line.push(enclosure);
            } else {
                escaped = false;
            }
            line.push(*byte);
        }
        line.push(enclosure);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(input: &str) -> Vec<Vec<Option<String>>> {
        fgetcsv_all(input.as_bytes(), b'|', b'"', Some(b'\\'))
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| cell.map(|c| String::from_utf8(c).unwrap()))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn reads_rows_with_enclosures_across_lines() {
        assert_eq!(
            rows("a|b\n\"c\nd\"|e\n\nf"),
            vec![
                vec![Some("a".into()), Some("b".into())],
                vec![Some("c\nd".into()), Some("e".into())],
                vec![None],
                vec![Some("f".into())],
            ]
        );
    }
}
