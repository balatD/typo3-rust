<?php

declare(strict_types=1);

// Source and flat constants.
return [
    'comments of nodes' => ["# one\n// two\na = 1\n/* three\n four */\nb {\n  # five\n  c = 2\n}\n# six\nd < b\n# seven\ne =< b\n# eight\nf := addToList(1)\n# nine\na = 2"],
    'comments of the root' => ["# customcategory=a=A\n\n# first\n# second\n\na = 1\n# last"],
    'comments that are lost' => ["a {\n  # before an empty line\n\n  # before a brace\n}\n# before unset\na >\nb = 1\n# before a condition\n[x]\n# before an import\n@import 'a'"],
    'comments that wait' => ["# waits\n# for the next\n}\nb = 1\n# x\n# before a missing copy\nc < missing\nd = 1"],
    'copy takes comments and values along' => ["# comment\na = 1\na = {\$x}\nb < a\nc.d = 1\n# other\nc < a", ['x' => 'X']],
    'previous values' => ["a = 1\na = 2\na := appendString(3)\nb = 1\nb = {\$x}\nb = 2", ['x' => 'X']],
    'original values' => ["a = x {\$one} {\$two ?? \$one} y\nb := appendString({\$one})\nc = {\$one}\nc =< lib.a\\.b\nd (\n  {\$one}\n  line\n)", ['one' => '1']],
    'line breaks of windows' => ["a = 1\r\n# x\r\nb (\r\n  one\r\n  two\r\n\r\n  three\r\n)\r\nc ( first\r\n  second\r\n)\r\nd (one)\r\n\r\ne = 2\r\n"],
    'line breaks' => ["b (\n  one\n  two\n\n  three\n)\nc ( first\n  second\n)\nd (one)\n\n \t \ne = 2\n"],
    'trailing blanks' => ["a = 1  \t\nb  =   2 \n  c { \n  d = 3 # no comment\n } # comment\n"],
    'words without operator' => ["a b\nfoo bar = 1\nc = 2"],
    'multibyte columns' => ["ä.ö = ü {\$ß} x\nä.ö := appendString(ü{\$ß})\n[ü == \"ö\"] # ä\n[end]\n@import 'ü' # x", ['ß' => 'ss']],
    'invalid lines' => ["foo\nfoo <\nfoo =<  # x\nfoo < .\nfoo :=\nfoo := bar\nfoo := bar(\nfoo := bar(x\nfoo := (x)\nfoo (\n)\nfoo ()\nfoo (a)\n@import\n@import ''\n@import 'a\n[]\n[a\n<INCLUDE_TYPOSCRIPT: x>\nfoo // x\nfoo /* x */\nfoo # x"],
    'block stop with rest' => ["a {\n  b = 1\n} // x\nc { } y\nd { # x\n}}\n"],
    'nested conditions' => ["[a[0] == \"]\"]\n[ELSE] // x\n[else]\n[END] /* x\ny */ z\n[GLOBAL]x\n[a == {\$b}]"],
    'multiline comments' => ["/* a */\n/* a */ b\n/*\n*/\n/**/\n/*/\nx */\na = 1 /* b */\n/* open"],
    'sorting' => ["b = 1\nA = 2\na = 3\nB = 4\n10 = 5\n9 = 6\na1 = 7\na.c = 8\na.B = 9\na_ = 10\nZ = 11\n_ = 12"],
    'escaped dots in references' => ["a\\.b.c = 1\nd < a\\.b\ne =< a\\.b.c\nf {\n g\\.h = 1\n i =< .g\\.h\n}"],
    'empty names' => ["= 1"],
    'empty names in blocks' => [". {\n}"],
    'blanks only' => [" \n\t\n\x0B\x0C\n"],
    'nothing' => [''],
];
