<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Site;

use PHPUnit\Framework\Attributes\Test;
use Symfony\Component\Yaml\Yaml;
use TYPO3\CMS\Core\Configuration\SiteWriter;
use TYPO3\CMS\Core\Settings\Settings;
use TYPO3\CMS\Core\Settings\SettingsDiff;
use TYPO3\CMS\Core\Site\Entity\SiteSettings;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records `Yaml::dump()` as the site writer calls it, the files `SiteWriter` writes over
 * existing ones and what `SettingsDiff` makes of changed settings.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/site/oracle/SiteWriterOracleTest.php
 */
final class SiteWriterOracleTest extends FunctionalTestCase
{
    private const STRINGS = [
        '', ' ', 'a', 'a b', ' a', 'a ', "a\nb", "a\n", "\n", "a\tb", "\t", "\r\n", "\u{a0}", "x\u{85}y", "\u{2028}", "\u{2029}x", "\u{feff}x", "x\u{feff}",
        "\u{3000}x", "x\u{3000}", "x\u{180e}", "x\u{2003}", "\x00", "\x01", "ab\x02c", "\x07\x08\x0b\x0c\x1b", "\x7f", 'null', 'Null', '~', '~a', 'true', 'TRUE', 'False', 'y', 'Y', 'n', 'yes', 'no', 'on', 'OFF',
        '.inf', '.INF', '-.inf', '.nan', '...', '..', '---', '-', '- a', '-a', '?', '? a', 'a?', '|', '|a', 'a|', '>', '<a', '=', '=a', 'a=b', '!', '!a', 'a!', '%', '%a%', 'a%b', '@a', 'a@b', '`a`', 'a`',
        'a:', 'a: b', 'a:b', ':', '{', '{a}', 'a}', '[a]', 'a]', 'a,b', '&a', 'a&b', '*a', 'a*', '#a', 'a#b', 'a #b', "'", "it's", "''''", "'a'", "a'b'c'd'e", '"', '"a"', 'a"b', "'\"", "it's \"x\"", '\\', 'a\\b', "'\\'", "\\n",
        '0', '1', '-1', '+1', '1.0', '1.50', '.5', '5.', '1e3', '1E-3', ' 1', '1 ', '1_000', '1_0.5_0', '0x1F', '0X1F', '0xZZ', '0o17', '-0o17', '017', '0b11', '1,000', '1.2.3', '1:30', '12:30:45', 'INF', 'NAN',
        '2024-01-01', '2024-1-1', '2024-01-01T10:00:00Z', '2024-01-01 10:00:00.5 +02:00', '2024-01-01 10:00', '20240101', '2024-01', '24-01-01',
        'https://example.com/', 'EXT:core/a.yaml', 't3://page?uid=1', '/de/', '%env(X)%', '%env("X")%/a', 'Vendor\\Class\\Name', "User-agent: *\r\nDisallow: /typo3/\r\n", 'ä', 'Übung', '日本語', '😀', 'a/b', '(a)', 'a;b', '$a', '^a', '_a', '+a', '__UNSET',
    ];

    private static function values(): array
    {
        $tree = ['b' => ['x' => null, 'y' => [], 'z' => [[]]], 'a' => [1, 'two', [3, 4], ['k' => 'v', 'l' => ['m' => ['n' => []]]]], '' => 'empty key', 5 => 'int', 'a b' => 1, '1.5' => 2, 'true' => true, 'key:' => false];
        return [
            [], [[]], [[], []], ['a' => []], [1 => 'a'], [0 => 'a', 2 => 'b'], [1 => 'a', 0 => 'b'], $tree, [$tree, [$tree]],
            ['floats' => [0.0, -0.0, 1.0, -1.5, 0.1, 1e14, 1e15, 1.0e25, 1.5e-7, 123456789.125, 1 / 3, INF, -INF]],
            ['ints' => [0, -1, PHP_INT_MAX, PHP_INT_MIN]],
            ['object' => (object)[], 'filled' => (object)['a' => (object)['b' => []], 'c' => [(object)[]]]],
            'string', 1, null, true, 1.0,
        ];
    }

    private const FILE = <<<'YAML'
        # comment
        rootPageId: 1
        languages:
          - { languageId: 0, title: English, base: /, fallbacks: '0' }
          - { languageId: 1, title: '%env(TITLE)%', base: '/%env(PATH)%/', nested: { a: 1, b: [x, y] } }
        base: 'https://%env(HOST)%/'
        zero: '0'
        nothing: ~
        10: ten
        9: nine
        empty: []
        '1.5': float
        settings: { deep: { er: 1 } }
        YAML;

    private const IMPORTING_FILE = <<<'YAML'
        imports:
          - { resource: 'other.yaml' }
        rootPageId: 1
        base: /own/
        languages:
          1: { title: Own }
        list: [own]
        YAML;

    private const IMPORTED_FILE = <<<'YAML'
        base: /imported/
        websiteTitle: Imported
        languages:
          - { languageId: 0, title: One }
          - { languageId: 1, title: Two }
        list: [imported]
        map: { a: 1, b: { c: 2 } }
        YAML;

    #[Test]
    public function record(): void
    {
        $dumps = [];
        foreach ([...array_map(static fn(string $string): array => ['key' => $string, $string => 'value', 'list' => [$string]], self::STRINGS), ...self::values()] as $value) {
            $dumps[] = [
                'value' => self::encode($value),
                'configuration' => Yaml::dump($value, 99, 2),
                'settings' => Yaml::dump($value, 99, 2, Yaml::DUMP_EMPTY_ARRAY_AS_SEQUENCE | Yaml::DUMP_OBJECT_AS_MAP),
            ];
        }

        $language = ['languageId' => 0, 'title' => 'English', 'base' => '/', 'fallbacks' => '0'];
        $second = ['languageId' => 1, 'title' => '%env(TITLE)%', 'base' => '/%env(PATH)%/', 'nested' => ['a' => 1, 'b' => ['x', 'y']]];
        $same = [
            'rootPageId' => 1, 'languages' => [$language, $second], 'base' => 'https://%env(HOST)%/', 'zero' => '0', 'nothing' => null,
            10 => 'ten', 9 => 'nine', 'empty' => [], '1.5' => 'float', 'settings' => ['deep' => ['er' => 1]],
        ];
        $imported = [
            'rootPageId' => 1, 'base' => '/own/', 'websiteTitle' => 'Imported', 'languages' => [['languageId' => 0, 'title' => 'One'], ['languageId' => 1, 'title' => 'Own']],
            'list' => ['imported', 'own'], 'map' => ['a' => 1, 'b' => ['c' => 2]],
        ];
        $files = [
            'none' => [],
            'folder' => ['other.txt' => ''],
            'existing' => ['config.yaml' => self::FILE],
            'importing' => ['config.yaml' => self::IMPORTING_FILE, 'other.yaml' => self::IMPORTED_FILE],
        ];
        $writes = [
            ['none', $same], ['none', []], ['none', ['base' => 'plain', 'a' => ['b' => 'c']]], ['folder', $same],
            ['existing', $same], ['existing', []], ['existing', ['rootPageId' => '1'] + $same], ['existing', array_reverse($same, true)],
            ['existing', ['languages' => [$second, $language]] + $same],
            ['existing', ['languages' => [$language, ['title' => 'Plain'] + $second]] + $same],
            ['existing', ['languages' => [$language, $second, ['languageId' => 2, 'title' => 'Third', 'list' => []]]] + $same],
            ['existing', ['languages' => []] + $same], ['existing', ['languages' => 'text'] + $same], ['existing', ['languages' => null] + $same],
            ['existing', ['base' => 'http://%env(HOST)%/%env(HOST)%'] + $same], ['existing', ['base' => '%env(HOST)%%env(OTHER)%'] + $same], ['existing', ['base' => '%env(A)%-%b%'] + $same],
            ['existing', ['zero' => ['a' => 'b']] + $same], ['existing', ['zero' => 0] + $same], ['existing', ['nothing' => 'something'] + $same], ['existing', ['empty' => ['a' => []]] + $same],
            ['existing', ['settings' => ['deep' => ['other' => '%new%']]] + $same], ['existing', ['settings' => ['deep' => []]] + $same], ['existing', ['new' => ['imports' => 1], 'Upper' => 1, '_x' => 1] + $same],
            ['existing', ['base' => '__UNSET'] + $same],
            ['importing', $imported], ['importing', ['websiteTitle' => 'Changed'] + $imported], ['importing', array_diff_key($imported, ['websiteTitle' => 1])],
            ['importing', ['languages' => array_reverse($imported['languages'])] + $imported], ['importing', ['map' => ['b' => ['c' => 2], 'a' => 1]] + $imported], ['importing', ['list' => ['own']] + $imported],
        ];
        $recordedWrites = [];
        $writer = $this->get(SiteWriter::class);
        $sites = $this->instancePath . '/typo3conf/sites';
        foreach ($writes as $index => [$fileSet, $configuration]) {
            foreach ([true, false] as $protect) {
                $identifier = 'site' . $index . ($protect ? 'p' : '');
                if ($files[$fileSet] !== []) {
                    GeneralUtility::mkdir_deep($sites . '/' . $identifier);
                }
                foreach ($files[$fileSet] as $name => $content) {
                    file_put_contents($sites . '/' . $identifier . '/' . $name, $content);
                }
                $case = ['files' => $files[$fileSet] ?: new \stdClass(), 'configuration' => self::encode($configuration), 'protect' => $protect];
                try {
                    $writer->write($identifier, $configuration, $protect);
                    $case['content'] = file_get_contents($sites . '/' . $identifier . '/config.yaml');
                } catch (\Throwable $error) {
                    $case['error'] = ['class' => $error::class, 'code' => $error->getCode(), 'message' => $error->getMessage()];
                }
                $recordedWrites[] = $case;
            }
        }

        $defaults = ['a.b' => 1, 'a.c' => '1', 'd' => [1, 2], 'e' => true, 'f.g.h' => 1.0];
        $diffs = [];
        foreach ([[], ['a' => ['b' => 5, 'x' => 1], 'd' => [1], 'f' => ['g' => ['h' => 2]]], ['a.b' => 5, 'a' => ['b' => 6], 'e' => false, 'other' => 1], ['f' => ['g' => ['h' => 2]], 'f.g.h' => 3], ['a' => 'text']] as $current) {
            foreach ([[], $defaults, ['a.b' => 1, 'a.c' => 1, 'd' => [2 => 1], 'f.g.h' => 1], ['a.b' => 5, 'a.c' => 'x', 'd' => [1], 'e' => false, 'f.g.h' => 2]] as $target) {
                foreach ([true, false] as $minify) {
                    $diff = SettingsDiff::create($current, new Settings($target), $minify ? SiteSettings::create(new Settings($defaults)) : null);
                    $diffs[] = [
                        'current' => self::encode($current), 'target' => self::encode($target), 'defaults' => $minify ? self::encode($defaults) : null,
                        'settings' => self::encode($diff->asArray()), 'json' => json_encode($diff),
                    ];
                }
            }
        }
        file_put_contents(
            __DIR__ . '/../tests/fixtures/site-writer.json',
            json_encode(['dumps' => $dumps, 'writes' => $recordedWrites, 'diffs' => $diffs], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR) . "\n"
        );
        self::assertCount(62, $recordedWrites);
    }

    /**
     * Arrays as `[key, value]` pairs, floats and objects wrapped, as `SiteOracleTest` records them.
     */
    private static function encode(mixed $value): mixed
    {
        if (is_float($value)) {
            return ['float' => is_finite($value) ? var_export($value, true) : (string)$value];
        }
        if (is_object($value)) {
            return ['object' => self::encode((array)$value)];
        }
        if (is_array($value)) {
            return array_map(static fn(int|string $key, mixed $item): array => [$key, self::encode($item)], array_keys($value), $value);
        }
        return $value;
    }
}
