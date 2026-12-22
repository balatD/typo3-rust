<?php

/*
 * Records the differences `DiffUtility` (lolli42/finediff) renders for pairs of texts, by word
 * and by character: hand-written edge cases and seeded random edits.
 *
 * Usage: Build/Scripts/rustOracle.sh backend-utility
 */

use TYPO3\CMS\Core\Utility\DiffGranularity;
use TYPO3\CMS\Core\Utility\DiffUtility;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';

$pairs = [
    ['', ''],
    ['', 'new'],
    ['old', ''],
    ['same', 'same'],
    ['a', 'b'],
    ['Hello world', 'Hello new world'],
    ['Hello new world', 'Hello world'],
    ['One. Two. Three.', 'One. Three. Two.'],
    ["Line one\nLine two\nLine three", "Line one\nLine 2\nLine three\nLine four"],
    ["Line one\r\nLine two", "Line one\nLine two"],
    ["First\n\nSecond", "First\nSecond"],
    [" leading\n", "\nleading "],
    ["\n", ''],
    ["a\r\n\r\nb", 'a b'],
    ['Übergröße für 5 € <b>&amp;</b>', 'Übergrößen für 10 € <i>& "mehr"</i> it\'s'],
    ['日本語のテキスト', '日本のテキストです'],
    ['1 2 3 4 5', '1 3 5 7'],
    ['i5:text c3 d2', 'd2 i5:text c3'],
    ['aaaa aaaa aaaa', 'aaaa aaaa'],
    ["tab\tseparated\tvalues", "tab separated\tvalue"],
    ['No', 'Yes'],
    // the search stops at a match of half the segment, although a longer one follows
    ['a b c d ', 'a b x b c d '],
    ['pages_1,pages_2,pages_3', 'pages_1,pages_3'],
];
mt_srand(20260101);
$words = ['TYPO3', 'the', 'a', 'content', 'über', 'page', '&', '<b>', '1', '12', 'record.', 'history.', "\n", "\r\n", '  ', "\t", 'and', 'and', '€', '…', '\n'];
$text = static function (int $length) use ($words): array {
    $list = [];
    for ($i = 0; $i < $length; $i++) {
        $list[] = $words[mt_rand(0, count($words) - 1)];
    }
    return $list;
};
for ($i = 0; $i < 400; $i++) {
    $from = $text(mt_rand(1, 40));
    $to = $from;
    for ($edit = mt_rand(1, 6); $edit > 0; $edit--) {
        array_splice($to, mt_rand(0, count($to)), mt_rand(0, 3), $text(mt_rand(0, 3)));
    }
    $glue = $i % 4 === 0 ? '' : ' ';
    $pairs[] = [implode($glue, $from), implode($glue, $to)];
}

$diffUtility = new DiffUtility();
$cases = [];
foreach ($pairs as [$from, $to]) {
    $cases[] = [
        'from' => $from,
        'to' => $to,
        'word' => $diffUtility->diff($from, $to),
        'character' => $diffUtility->diff($from, $to, DiffGranularity::CHARACTER),
    ];
}
file_put_contents($argv[1], json_encode($cases, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR) . "\n");
echo count($cases), " cases\n";
