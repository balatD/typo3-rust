<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
foreach (['NotesProcessor', 'ConditionProvider', 'ConditionFunctions', 'PageRendererHooks'] as $class) {
    require_once __DIR__ . '/Extensions/rust_oracle_code/Classes/' . $class . '.php';
}

/**
 * Records pages with the code of an extension: a data processor by its class and its alias, in all content
 * objects and in other processors, functions and variables for conditions, and the hooks of the page renderer.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ExtensionCodeOracleTest.php
 */
final class ExtensionCodeOracleTest extends FrontendLoginOracleTest
{
    protected const FIXTURE = 'extension-code.json';

    private const PUBLIC_FILES = 'EXT:rust_oracle_code/Resources/Public/';
    private const NOTES = '{notes.text}|{notes.record}|{notes.known}|{notes.object}|{notes.own}';
    private const LINE = '{item.notes.text}|{item.notes.record}|{item.notes.known}|{item.notes.object}|{item.notes.own};';

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
        'crates/frontend/oracle/Extensions/rust_oracle_code',
    ];

    private static function page(array $typoScript, string $expected = '', array $paths = ['/']): array
    {
        return [array_map(self::get_(...), $paths), [], ['page >', 'page = PAGE', ...$typoScript], [], [], $expected];
    }

    private static function fluid(string $template, array $processors): array
    {
        $lines = ['page.10 = FLUIDTEMPLATE', 'page.10.template = TEXT', 'page.10.template.value = ' . $template];
        foreach ($processors as $line) {
            $lines[] = 'page.10.dataProcessing.' . $line;
        }
        return $lines;
    }

    public static function scenarios(): \Generator
    {
        $class = \TYPO3\CMS\RustOracleCode\NotesProcessor::class;
        yield 'processor: class' => self::page(self::fluid(self::NOTES, ['10 = ' . $class, '10.text = a', '10.text.wrap = <|>', '10.text.htmlSpecialChars = 1']), '&lt;a&gt;');
        yield 'processor: class with a backslash' => self::page(self::fluid(self::NOTES, ['10 = \\' . $class]));
        yield 'processor: alias' => self::page(self::fluid(self::NOTES, ['10 = oracle-notes', '10.text.field = title']), 'pages:');
        yield 'processor: another name of the class' => self::page(self::fluid(self::NOTES, ['10 = ' . strtolower($class)]));
        yield 'processor: another name of the alias' => self::page(self::fluid(self::NOTES, ['10 = Oracle-Notes']));
        yield 'processor: condition' => self::page(self::fluid(self::NOTES . '{other.known}', ['10 = oracle-notes', '10.if.isTrue = 0', '20 = oracle-notes', '20.as = other', '20.if.isTrue = 1']), 'data');
        yield 'processor: order' => self::page(self::fluid('{second.known}', ['20 = oracle-notes', '20.as = second', '3 = oracle-notes', '3.as = first']), 'first');
        yield 'processor: error' => self::page(self::fluid('x', ['10 = oracle-notes', '10.fail = 1']));
        yield 'processor: in records' => self::page(self::fluid('<f:for each="{items}" as="item">' . self::LINE . '</f:for>', [
            '10 = database-query', '10.table = pages', '10.pidInList = 1', '10.max = 3', '10.orderBy = uid', '10.as = items',
            '10.dataProcessing.10 = oracle-notes', '10.dataProcessing.10.text.field = title',
        ]), 'pages:');
        yield 'processor: in a menu' => self::page(self::fluid('<f:for each="{items}" as="item">' . self::LINE . '</f:for>', [
            '10 = menu', '10.special = directory', '10.special.value = 1', '10.as = items',
            '10.dataProcessing.10 = ' . $class, '10.dataProcessing.10.text.field = uid',
        ]), 'pages:');
        yield 'processor: page view' => self::page([
            'page.10 = PAGEVIEW', 'page.10.paths.10 = EXT:rust_oracle_code/Resources/Private/',
            'page.10.dataProcessing.10 = oracle-notes', 'page.10.dataProcessing.10.text = view',
        ], 'view|');

        $conditions = [];
        foreach ([
            'oracle["name"] == "code"', 'oracle["numbers"][1] == 2', '2 in oracle["numbers"]', 'oracleSite() == "website-local"',
            'oracleSite("x") == "x"', 'oracleSite("x", "y") == "x"', 'oracleMissing()', 'traverse(oracle, "name") == "code"',
        ] as $index => $condition) {
            array_push($conditions, '[' . $condition . ']', 'page.' . (10 + $index) . ' = TEXT', 'page.' . (10 + $index) . '.value = (' . $index . ')', '[global]');
        }
        yield 'conditions' => self::page($conditions, '(0)', ['/', '/hide-at-login']);

        yield 'conditions: exception' => self::page(['page.10 = TEXT', '[oracleFail()]', 'page.10.value = a', '[global]']);
        yield 'conditions: property of an array' => self::page(['page.10 = TEXT', '[oracle.name == "code"]', 'page.10.value = a', '[global]']);
        $files = [
            'config.inlineStyle2TempFile = 0', 'config.removeDefaultJS = 0',
            'page.includeCSSLibs.lib = ' . self::PUBLIC_FILES . 'lib.css', 'page.includeCSS.one = ' . self::PUBLIC_FILES . 'before.css',
            'page.includeCSS.two = ' . self::PUBLIC_FILES . 'lib.css', 'page.includeCSS.two.media = screen',
            'page.includeJS.a = ' . self::PUBLIC_FILES . 'a.js', 'page.includeJSFooter.a = ' . self::PUBLIC_FILES . 'a.js',
            'page.jsInline.10 = TEXT', 'page.jsInline.10.value = let a = 1;', 'page.cssInline.10 = TEXT', 'page.cssInline.10.value = b {}',
            'page.headerData.10 = TEXT', 'page.headerData.10.value = <!-- own -->', 'page.10 = TEXT', 'page.10.value = content',
        ];
        yield 'hooks' => self::page($files, 'after.css', ['/', '/']);
        yield 'hooks: with uncached content' => self::page([...$files, 'page.20 = COA_INT', 'page.20.10 = TEXT', 'page.20.10.value = uncached'], 'after.css', ['/', '/']);
        yield 'hooks: nothing included' => self::page(['page.10 = TEXT', 'page.10.value = content'], 'before: 0');
    }

    protected function assertRecorded(array $steps): void
    {
        foreach ($steps as $step) {
            self::assertStringContainsString($this->expected, $step['response']['body']);
        }
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $hooks = $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_pagerenderer.php'];
        $environment['pageRendererHooks'] = [array_values($hooks['render-preProcess']), array_values($hooks['render-postProcess'])];
        foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator(__DIR__ . '/Extensions/rust_oracle_code/Resources/Public', \FilesystemIterator::SKIP_DOTS)) as $file) {
            touch($file->getPathname(), 1733300000);
        }
        clearstatcache();
        $environment['mtime'] = 1733300000;
        return $environment;
    }
}
