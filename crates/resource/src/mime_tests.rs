use super::*;

/// What `finfo` of the functional test image (PHP 8.2, libmagic 5.43) reports.
#[test]
fn detects_like_libmagic() {
    let cases: [(&[u8], &str); 26] = [
        (b"a", "application/octet-stream"),
        (b"ab", "application/octet-stream"),
        (b"ab\n", "text/plain"),
        (b"{}", "application/json"),
        ("ü".as_bytes(), "text/plain"),
        (b"ccc", "text/plain"),
        (b"", "application/x-empty"),
        (b"myData", "text/plain"),
        (b"<?php\necho 1;\n", "text/x-php"),
        (
            b"<!DOCTYPE html>\n<html><head><title>x</title></head><body></body></html>\n",
            "text/html",
        ),
        (b"<html>\n<body>x</body>\n</html>\n", "text/html"),
        (b"<?xml version=\"1.0\"?>\n<root/>\n", "text/xml"),
        (
            b"<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n",
            "image/svg+xml",
        ),
        (
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
            "image/svg+xml",
        ),
        (b"{\"a\": 1}\n", "application/json"),
        (b"[1, 2]", "application/json"),
        (b"#!/bin/sh\necho 1\n", "text/x-shellscript"),
        (b"body { color: red; }\n", "text/plain"),
        (b"function a() { return 1; }\n", "text/plain"),
        (b"a,b,c\n1,2,3\n", "text/plain"),
        (b"a,b\n1,2\n3,4\n", "text/csv"),
        ("Grüße\n".as_bytes(), "text/plain"),
        (b"Gr\xfc\xdfe\n", "text/plain"),
        (
            b"#include <stdio.h>\nint main() { return 0; }\n",
            "text/x-c",
        ),
        (b"foo: bar\nbaz: 1\n", "text/plain"),
        (b"content_6b1fb57e29db5605456084", "text/plain"),
    ];
    for (data, expected) in cases {
        assert_eq!(
            magic_mime_type(data).unwrap(),
            expected,
            "{:?}",
            String::from_utf8_lossy(data)
        );
    }
}
