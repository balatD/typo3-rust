<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/WebRequests.php';

/**
 * Records content objects and options of TypoScript that the other recordings do not have: links to pages a
 * visitor may not see, records of categories, SVG, labels for JavaScript, assets of templates.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/TypoScriptOptionsOracleTest.php
 */
final class TypoScriptOptionsOracleTest extends FrontendLoginOracleTest
{
    use WebRequests;

    protected const FIXTURE = 'typoscript-options.json';

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
        'crates/frontend/oracle/Extensions/rust_oracle_files',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
    ];

    private const MTIME = 1733300000;
    private const EMPTY_PAGE = ['page >', 'page = PAGE', 'page.1 = TEXT', 'page.1.value = Content'];

    public static function scenarios(): \Generator
    {
        yield from self::restrictedLinkScenarios();
        yield from self::categoryScenarios();
        yield from self::svgScenarios();
        yield from self::labelScenarios();
        yield from self::assetScenarios();
        yield from self::dateScenarios();
    }

    private static function page(array $lines, array $sql = [], array $steps = []): array
    {
        return [$steps ?: [self::get_('/'), self::get_('/', ['time' => 5]), self::get_('/de/public', ['time' => 6])], [], [...self::EMPTY_PAGE, ...$lines], $sql];
    }

    private static function restrictedLinkScenarios(): \Generator
    {
        $links = ['page.10 = COA'];
        foreach ([
            'parameter = 3', 'parameter = 3,98', 'parameter = 3#c8', 'parameter = 6 _blank css "Title"', 'parameter = 7', 'parameter = 2',
            "parameter = 3\nadditionalParams = &foo=bar", "parameter = 3\nlinkAccessRestrictedPages = 1", "parameter = 3\nlinkAccessRestrictedPages = 0",
            "parameter = 3\nreturnLast = url", "parameter = 13", "parameter = 3\nforceAbsoluteUrl = 1", "parameter = 3\nATagParams = class=\"own\" rel=\"x\"",
            "parameter = t3://page?uid=5",
        ] as $index => $link) {
            $name = 'page.10.' . (10 * ($index + 1));
            array_push($links, $name . ' = TEXT', $name . '.value = Link ' . $index, $name . '.wrap = [|]');
            foreach (explode("\n", $link) as $line) {
                $links[] = $name . '.typolink.' . $line;
            }
        }
        $steps = [self::get_('/'), self::get_('/de/'), self::get_('/?type=0'), self::login(), self::get_('/', ['time' => 2])];
        foreach ([
            'page' => ['typolinkLinkAccessRestrictedPages = 2'],
            'with parameters' => ['typolinkLinkAccessRestrictedPages = 2', 'typolinkLinkAccessRestrictedPages_addParams = &return_url=###RETURN_URL###&pageId=###PAGE_ID###'],
            'with attributes' => ['typolinkLinkAccessRestrictedPages = 2', 'typolinkLinkAccessRestrictedPages.ATagParams = class="restricted" data-x="&quot;1"'],
            'none' => ['typolinkLinkAccessRestrictedPages = NONE'],
            'none with parameters' => ['typolinkLinkAccessRestrictedPages = NONE', 'typolinkLinkAccessRestrictedPages_addParams = &x=1'],
            'zero' => ['typolinkLinkAccessRestrictedPages = 0'],
            'restricted page' => ['typolinkLinkAccessRestrictedPages = 6'],
            'unknown page' => ['typolinkLinkAccessRestrictedPages = 999'],
            'hidden page' => ['typolinkLinkAccessRestrictedPages = 9'],
            'text' => ['typolinkLinkAccessRestrictedPages = login'],
            // Not a shortcut to a restricted page: the original never ends
        ] as $name => $config) {
            yield 'links to restricted pages: ' . $name => self::page([...$links, ...array_map(static fn(string $line): string => 'config.' . $line, $config)], [], $steps);
        }
        $menu = ['page.10 = HMENU', 'page.10.1 = TMENU', 'page.10.1.NO.wrapItemAndSub = [|]', 'page.10.1.expAll = 1', 'page.10.2 < page.10.1'];
        yield 'menu with links to restricted pages' => self::page([...$menu, 'config.typolinkLinkAccessRestrictedPages = 2'], [], $steps);
    }

    private static function categoryScenarios(): \Generator
    {
        $sql = [
            "INSERT INTO sys_category (uid, pid, title, hidden, sys_language_uid) VALUES (1, 0, 'First', 0, 0)",
            "INSERT INTO sys_category (uid, pid, title, hidden, sys_language_uid) VALUES (2, 0, 'Second', 0, 0)",
            "INSERT INTO sys_category (uid, pid, title, hidden, sys_language_uid) VALUES (3, 0, 'Hidden', 1, 0)",
        ];
        foreach ([[1, 2, 'pages', 'categories', 1], [1, 5, 'pages', 'categories', 2], [1, 3, 'pages', 'categories', 3], [2, 2, 'pages', 'categories', 1], [2, 11, 'pages', 'other', 2], [3, 11, 'pages', 'categories', 1], [1, 1, 'tt_content', 'categories', 1], [2, 1, 'tt_content', 'categories', 2], [2, 7, 'tt_content', 'categories', 1], [1, 8, 'tt_content', 'categories', 3], [1, 2, 'tt_content', 'categories', 4]] as [$category, $record, $table, $field, $sorting]) {
            $sql[] = "INSERT INTO sys_category_record_mm (uid_local, uid_foreign, tablenames, fieldname, sorting, sorting_foreign) VALUES ($category, $record, '$table', '$field', $sorting, 1)";
        }
        $sql[] = "INSERT INTO tt_content (uid, pid, CType, header, sys_language_uid, l18n_parent) VALUES (20, 1, 'text', 'Alle', 1, 1)";
        $render = ['page.10 = RECORDS'];
        foreach (['pages' => 'title', 'tt_content' => 'header'] as $table => $field) {
            array_push($render, 'page.10.conf.' . $table . ' = TEXT', 'page.10.conf.' . $table . '.dataWrap = [' . $table . '-{field:uid}-{field:' . $field . '}-{field:_categories}]');
        }
        foreach ([
            'one' => ['categories = 1', 'tables = pages'],
            'several' => ['categories = 2,1,1', 'tables = pages, tt_content'],
            'content' => ['categories = 1,2', 'tables = tt_content'],
            'hidden and unknown' => ['categories = 3,99,x,1', 'tables = pages'],
            'other field' => ['categories = 2', 'categories.relation = other', 'tables = pages'],
            'field from data' => ['categories.field = uid', 'categories.relation.data = field:nothing', 'tables = pages'],
            'without access check' => ['categories = 1', 'tables = tt_content', 'dontCheckPid = 1'],
            'source first' => ['categories = 1', 'source = 14', 'tables = pages'],
            'unknown table' => ['categories = 1', 'tables = nothing'],
            'none' => ['categories = ', 'tables = pages'],
            'wrapped' => ['categories = 1', 'tables = pages', 'wrap = <ul>|</ul>', 'stdWrap.case = upper'],
        ] as $name => $options) {
            $lines = array_map(static fn(string $line): string => 'page.10.' . $line, $options);
            if ($name === 'unknown table' || $name === 'one' || $name === 'wrapped') {
                $lines[] = 'page.10.conf.tt_content >';
            }
            if ($name === 'content') {
                $lines[] = 'page.10.conf.pages >';
            }
            yield 'records of categories: ' . $name => self::page([...$render, ...$lines], $sql, [self::get_('/'), self::get_('/de/'), self::get_('/de/public'), self::login(), self::get_('/', ['time' => 3])]);
        }
    }

    private static function svgScenarios(): \Generator
    {
        $file = 'EXT:rust_oracle_files/Resources/Public/Images/logo.svg';
        foreach ([
            'file' => ['src = ' . $file],
            'file with size' => ['src = ' . $file, 'width = 50', 'height.wrap = 2|0'],
            'stored file' => ['src = fileadmin/readme.txt', 'width = 1.5', 'height = x'],
            'missing' => ['src = EXT:rust_oracle_files/Resources/Public/Images/missing.svg'],
            'private' => ['src = EXT:rust_oracle_files/Resources/Private/secret.svg', 'value = <g/>'],
            'nothing' => [],
            'address' => ['src = https://example.com/a.svg?x=1&y=2'],
            'wrapped' => ['src = ' . $file, 'stdWrap.wrap = <div>|</div>'],
            'value' => ['renderMode = inline', 'value = <rect width="1" height="1"/>', 'width = 20'],
            'value and missing file' => ['renderMode = inline', 'src = fileadmin/missing.svg', 'value.field = title', 'stdWrap.wrap = <b>|</b>'],
            'no value' => ['renderMode = inline', 'value = 0', 'stdWrap.wrap = <b>|</b>'],
            'other mode' => ['renderMode = other', 'src = ' . $file],
            'inline' => ['renderMode = inline', 'src = ' . $file],
            'inline with size' => ['renderMode = inline', 'src = ' . $file, 'width = 50', 'height = 1.5', 'stdWrap.wrap = <b>|</b>'],
            'inline icon' => ['renderMode = inline', 'src = EXT:core/Resources/Public/Images/typo3_orange.svg', 'value = <g/>'],
            'inline file that is no svg' => ['renderMode = inline', 'src = fileadmin/readme.txt', 'value = <g/>'],
        ] as $name => $options) {
            yield 'svg: ' . $name => self::page(['page.10 = SVG', ...array_map(static fn(string $line): string => 'page.10.' . $line, $options)]);
        }
    }

    private static function labelScenarios(): \Generator
    {
        $file = 'EXT:frontend/Resources/Private/Language/locallang_tca.xlf';
        foreach ([
            'file' => ['a = ' . $file],
            'prefix' => ['a = ' . $file, 'a.selectionPrefix = pages.', 'a.stripFromSelectionName = pages.'],
            'only stripped' => ['a = ' . $file, 'a.stripFromSelectionName = pages'],
            'zero' => ['a = ' . $file, 'a.selectionPrefix = 0'],
            'domain' => ['a = frontend.tca'],
            'several' => ['a = ' . $file, 'a.selectionPrefix = pages.doktype', 'b = EXT:core/Resources/Private/Language/locallang_common.xlf', 'b.selectionPrefix = y'],
            'condition' => ['a = ' . $file, 'a.if.isTrue = 0', 'b = ' . $file, 'b.if.isTrue = 1', 'b.selectionPrefix = pages.doktype'],
            'missing' => ['a = EXT:frontend/Resources/Private/Language/missing.xlf'],
            'nothing' => ['a = '],
        ] as $name => $options) {
            yield 'labels: ' . $name => self::page(array_map(static fn(string $line): string => 'page.inlineLanguageLabelFiles.' . $line, $options));
        }
        yield 'labels with settings and without a head' => self::page(['page.inlineSettings.x.y = 1', 'page.inlineLanguageLabelFiles.a = ' . $file, 'page.inlineLanguageLabelFiles.a.selectionPrefix = pages.doktype', 'page.10 = COA_INT', 'page.10.10 = TEXT', 'page.10.10.value = uncached']);
    }

    private static function assetScenarios(): \Generator
    {
        $template = static fn(string $source): array => ['page.10 = FLUIDTEMPLATE', 'page.10.template = TEXT', 'page.10.template.value = ' . $source, 'page.10.variables.name = TEXT', 'page.10.variables.name.value = <Name>'];
        $header = '<f:section name="HeaderAssets"><meta name="a" content="{name}"></f:section>';
        $footer = '<f:section name="FooterAssets"><script>let a = "{data.uid}";</script></f:section>';
        yield 'assets of a template: header' => self::page($template($header . 'Body {name}'));
        yield 'assets of a template: footer' => self::page($template($footer . 'Body'));
        yield 'assets of a template: both' => self::page($template($header . $footer . 'Body'));
        yield 'assets of a template: empty' => self::page($template('<f:section name="HeaderAssets"> </f:section><f:section name="FooterAssets">0</f:section>Body'));
        yield 'assets of a template: twice' => self::page([...$template($header . 'Body'), 'page.20 < page.10']);
        yield 'assets of a template: uncached' => self::page([...$template($header . $footer . 'Body'), 'page.20 = COA_INT', 'page.20.10 < page.10', 'page.10 >']);
    }

    private static function dateScenarios(): \Generator
    {
        $steps = [self::get_('/'), self::get_('/de/public', ['time' => 1])];
        foreach (['' => 'UTC', 'Europe/Berlin' => 'Berlin', 'Europe/London' => 'London'] as $zone => $name) {
            $lines = [];
            foreach ([
                "value = 1733300000\nformattedDate = LONG", "value = 1720000000\nformattedDate = FULL", "value = 1720000000\nformattedDate = LONGDATE\nformattedDate.locale = fr-FR",
                "value = 2024-12-24 18:00\nformattedDate = mediumdate", "value =\nformattedDate = d. MMMM y, HH:mm", "value = 0\nformattedDate = shorttime",
                "value = 1733300000\nformattedDate = 1", "value = 1733300000\nformattedDate = LLLL ''yy' x'\nformattedDate.locale = de_AT.UTF-8", "value = 1733300000\nformattedDate.locale = cs",
                "value = 1733300000\nformattedDate = EEEE\nformattedDate.locale.field = title", "value = 1733300000\nstrftime = %A, %d. %B %Y ä %e %U", "value = 1733300000\nstrftime = %H:%M %Z\nstrftime.GMT = 1",
                "value = 1733300000\nstrftime = %c | %x | %X", "value = -1\nformattedDate = medium",
            ] as $index => $date) {
                array_push($lines, 'page.' . (10 + $index) . ' = TEXT', 'page.' . (10 + $index) . '.wrap = [|]');
                foreach (explode("\n", $date) as $line) {
                    $lines[] = 'page.' . (10 + $index) . '.' . $line;
                }
            }
            array_push(
                $lines,
                'page.90 = FLUIDTEMPLATE',
                'page.90.template = TEXT',
                'page.90.template.value = <f:format.date pattern="EEEE, d. MMMM y">1720000000</f:format.date>|<f:format.date pattern="LONG" locale="pl-PL">2024-12-24 18:00</f:format.date>|<f:format.date pattern="full" locale="sv" date="1733300000"/>|<f:format.date format="%A %d. %B ä %c">1720000000</f:format.date>|<f:format.date format="%a %b %x %X" locale="it">@1720000000</f:format.date>',
            );
            yield 'dates: ' . $name => [$steps, ['SYS' => ['phpTimeZone' => $zone]], [...self::EMPTY_PAGE, ...$lines], []];
        }
    }

    protected function setUp(): void
    {
        parent::setUp();
        foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator(__DIR__ . '/Extensions/rust_oracle_files', \FilesystemIterator::SKIP_DOTS)) as $file) {
            touch($file->getPathname(), self::MTIME);
        }
    }

    protected function environment(): array
    {
        return ['mtime' => self::MTIME] + parent::environment();
    }
}
