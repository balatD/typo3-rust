//! QR codes as SVG like those TYPO3 renders with bacon/bacon-qr-code, with the lowest error
//! correction.

use qrcodegen::{Mask, QrCode, QrCodeEcc, QrSegment, Version};

use crate::Error;

type Modules = Vec<Vec<bool>>;

/// The code `TotpProvider` renders: 225 pixels with a margin of four modules.
pub fn svg(content: &str) -> Result<String, Error> {
    svg_with(content, 225, 4)
}

/// `Writer::writeString()`.
pub fn svg_with(content: &str, size: usize, margin: usize) -> Result<String, Error> {
    let modules = encode(content)?;
    let scale = size as f64 / (modules.len() + 2 * margin) as f64;
    let scale = (scale * 1000.0).round() / 1000.0;
    let path = path(modules);
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 {size} {size}\"><rect x=\"0\" y=\"0\" width=\"{size}\" height=\"{size}\" fill=\"#ffffff\"/><g transform=\"scale({scale})\"><g transform=\"translate({margin},{margin})\"><path fill-rule=\"evenodd\" d=\"{path}\" fill=\"#000000\"/></g></g></svg>\n"
    ))
}

fn writer_error(message: &str) -> Error {
    Error::exception("BaconQrCode\\Exception\\WriterException", 0, message)
}

/// `chooseMode()` and `appendBytes()`: digits, capital letters, or bytes in ISO-8859-1.
fn segment(content: &str) -> Result<QrSegment, Error> {
    if QrSegment::is_numeric(content) {
        return Ok(QrSegment::make_numeric(content));
    }
    if QrSegment::is_alphanumeric(content) {
        return Ok(QrSegment::make_alphanumeric(content));
    }
    let bytes: Result<Vec<u8>, _> = content.chars().map(|c| u8::try_from(c as u32)).collect();
    let bytes = bytes.map_err(|_| writer_error("Could not encode content to ISO-8859-1"))?;
    Ok(QrSegment::make_bytes(&bytes))
}

/// `Encoder::encode()`: the mask is chosen with the penalties of the original, which differ from
/// those of the crate.
fn encode(content: &str) -> Result<Modules, Error> {
    let segments = [segment(content)?];
    let mut best: Option<(i64, Modules)> = None;
    for mask in 0..8 {
        let code = QrCode::encode_segments_advanced(
            &segments,
            QrCodeEcc::Low,
            Version::MIN,
            Version::MAX,
            Some(Mask::new(mask)),
            false,
        );
        let code = code.map_err(|_| writer_error("Data too big"))?;
        let row = |y| (0..code.size()).map(|x| code.get_module(x, y)).collect();
        let modules: Modules = (0..code.size()).map(row).collect();
        let penalty = penalty(&modules);
        if best.as_ref().is_none_or(|(lowest, _)| penalty < *lowest) {
            best = Some((penalty, modules));
        }
    }
    Ok(best.expect("there are eight masks").1)
}

/// The four rules of `MaskUtil`.
fn penalty(modules: &Modules) -> i64 {
    let size = modules.len();
    let columns: Modules = (0..size)
        .map(|x| modules.iter().map(|row| row[x]).collect())
        .collect();
    let lines = || modules.iter().chain(&columns);
    let mut penalty = 0;
    for line in lines() {
        for run in line.chunk_by(|a, b| a == b) {
            if run.len() >= 5 {
                penalty += run.len() as i64 - 2;
            }
        }
        penalty += 40 * finder_patterns(line);
    }
    for rows in modules.windows(2) {
        for x in 1..size {
            let first = rows[0][x - 1];
            if [rows[0][x], rows[1][x - 1], rows[1][x]] == [first; 3] {
                penalty += 3;
            }
        }
    }
    let dark = lines().flatten().filter(|module| **module).count() as f64 / 2.0;
    let variance = (dark / (size * size) as f64 - 0.5).abs() * 20.0;
    penalty + 10 * variance.floor() as i64
}

/// How often a line looks like the middle of a finder pattern next to four light modules.
fn finder_patterns(line: &[bool]) -> i64 {
    const PATTERN: [bool; 7] = [true, false, true, true, true, false, true];
    let is_light = |modules: Option<&[bool]>| modules.is_some_and(|m| !m.contains(&true));
    let found = line.windows(7).enumerate().filter(|(at, window)| {
        *window == PATTERN
            && (is_light(line.get(at + 7..at + 11))
                || at
                    .checked_sub(4)
                    .is_some_and(|start| is_light(line.get(start..*at))))
    });
    found.count() as i64
}

/// The outlines of the dark modules, then the three finder patterns.
fn path(mut modules: Modules) -> String {
    let size = modules.len();
    for (x, y) in [(0, 0), (size - 7, 0), (0, size - 7)] {
        for row in &mut modules[y..y + 7] {
            row[x..x + 7].fill(false);
        }
    }
    let mut path = String::new();
    for y in 0..size {
        for x in 0..size {
            if modules[y][x] {
                let edge = follow_edge(&modules, x, y);
                fill_edge(&mut modules, &edge);
                draw(&mut path, &corners(&edge));
            }
        }
    }
    let n = size as i64;
    for i in 0..3 {
        let (near, far) = (i, 7 - i);
        draw(
            &mut path,
            &[(near, near), (near, far), (far, far), (far, near)],
        );
    }
    for i in 0..3 {
        let (near, far) = (i, 7 - i);
        draw(
            &mut path,
            &[
                (n - near, near),
                (n - far, near),
                (n - far, far),
                (n - near, far),
            ],
        );
    }
    for i in 0..3 {
        let (near, far) = (i, 7 - i);
        draw(
            &mut path,
            &[
                (near, n - near),
                (far, n - near),
                (far, n - far),
                (near, n - far),
            ],
        );
    }
    path
}

type Point = (i64, i64);

fn is_dark(modules: &Modules, x: i64, y: i64) -> bool {
    let row = usize::try_from(y).ok().and_then(|y| modules.get(y));
    let module = usize::try_from(x).ok().and_then(|x| row?.get(x));
    module.copied().unwrap_or(false)
}

/// `EdgeIterator::findEdge()`: around the dark area that has its first module here.
fn follow_edge(modules: &Modules, x: usize, y: usize) -> Vec<Point> {
    let start = (x as i64, y as i64);
    let (mut x, mut y) = start;
    let (mut dx, mut dy) = (0, 1);
    let mut points = Vec::new();
    loop {
        points.push((x, y));
        x += dx;
        y += dy;
        if (x, y) == start {
            return points;
        }
        let left = is_dark(modules, x + (dx + dy - 1) / 2, y + (dy - dx - 1) / 2);
        let right = is_dark(modules, x + (dx - dy - 1) / 2, y + (dy + dx - 1) / 2);
        if right {
            (dx, dy) = (-dy, dx);
        } else if !left {
            (dx, dy) = (dy, -dx);
        }
    }
}

/// `xorEdge()`: inverts the area, so that the holes in it are the next ones.
fn fill_edge(modules: &mut Modules, points: &[Point]) {
    let right = points.iter().map(|point| point.0).max().unwrap_or(0);
    let mut last = points[0].1;
    for &(x, y) in &points[1..] {
        if y != last {
            for module in &mut modules[y.min(last) as usize][x as usize..right as usize] {
                *module = !*module;
            }
            last = y;
        }
    }
}

/// `getSimplifiedPoints()`.
fn corners(points: &[Point]) -> Vec<Point> {
    let count = points.len();
    let is_corner = |i: &usize| {
        let (before, point) = (points[(i + count - 1) % count], points[*i]);
        let after = points[(i + 1) % count];
        !(before.0 == point.0 && point.0 == after.0) && !(before.1 == point.1 && point.1 == after.1)
    };
    (0..count).filter(is_corner).map(|i| points[i]).collect()
}

fn draw(path: &mut String, points: &[Point]) {
    for (i, (x, y)) in points.iter().enumerate() {
        path.push(if i == 0 { 'M' } else { 'L' });
        path.push_str(&format!("{x} {y}"));
    }
    path.push('Z');
}
