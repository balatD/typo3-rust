<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/ImageTools.php';
require_once __DIR__ . '/WebRequests.php';

/**
 * Records stylesheets, scripts, icons and other resources that are files of a storage: paths below
 * `fileadmin/` and identifiers "FAL:…" in TypoScript and Fluid, with the index records they leave behind.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/StoredAssetsOracleTest.php
 */
final class StoredAssetsOracleTest extends FrontendLoginOracleTest
{
    use ImageTools;
    use WebRequests;

    protected const FIXTURE = 'stored-assets.json';

    private const PROCESSOR_PATH = '/tmp/typo3-stored-assets-processor/';
    private const MTIME = 1733300000;

    private const FILES = [
        'fileadmin/site.css' => "body { color: red; background: url(logo.svg) }\n@import url('theme/more.css');\n",
        'fileadmin/theme/more.css' => ".more { background: url(\"../logo.svg\") }\n",
        'fileadmin/site.js' => "let site = 1;\n",
        'fileadmin/with space & more.css' => "a {}\n",
        'fileadmin/icon.png' => "\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89",
        'fileadmin/logo.svg' => '<svg xmlns="http://www.w3.org/2000/svg" width="60" height="30"/>',
        'fileadmin/file.php.css' => "b {}\n",
        'private/private.css' => "body { margin: 0 }\n",
        'uploads/other.css' => "d {}\n",
        'typo3temp/assets/generated.css' => "e {}\n",
    ];

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
        'crates/frontend/oracle/Extensions/rust_oracle_files',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
        'GFX' => ['processor' => 'ImageMagick', 'processor_path' => self::PROCESSOR_PATH],
    ];

    /** A second storage that is not public. */
    private const PRIVATE_STORAGE = "INSERT INTO sys_file_storage (uid, pid, name, driver, configuration, is_default, is_browsable, is_public, is_writable, is_online) VALUES (2, 0, 'private', 'Local', '<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\" ?><T3FlexForms><data><sheet index=\"sDEF\"><language index=\"lDEF\"><field index=\"basePath\"><value index=\"vDEF\">private/</value></field><field index=\"pathType\"><value index=\"vDEF\">relative</value></field><field index=\"caseSensitive\"><value index=\"vDEF\">1</value></field></language></sheet></data></T3FlexForms>', 0, 1, 0, 1, 1)";

    private static function scenario(array $typoScript, string $expected = '', array $configuration = [], array $sql = []): array
    {
        return [
            [self::get_('/'), self::get_('/', ['time' => 5]), self::get_('/public', ['time' => 6])],
            $configuration,
            ['page >', 'page = PAGE', 'page.1 = TEXT', 'page.1.value = Content', ...$typoScript],
            [self::PRIVATE_STORAGE, ...$sql],
            [],
            $expected,
        ];
    }

    private static function fluid(string ...$templates): array
    {
        $lines = [];
        foreach ($templates as $index => $template) {
            $name = 'page.' . (10 * ($index + 1));
            array_push($lines, $name . ' = FLUIDTEMPLATE', $name . '.template = TEXT', $name . '.template.value = [' . $template . ']');
        }
        return $lines;
    }

    public static function scenarios(): \Generator
    {
        $paths = [
            'stylesheet' => 'fileadmin/site.css',
            'leading slash' => '/fileadmin/site.css',
            'identifier' => 'FAL:1:/site.css',
            'name with a space' => 'fileadmin/with space & more.css',
            'missing' => 'fileadmin/missing.css',
            'folder' => 'fileadmin/theme/',
            'detour' => 'fileadmin/theme/../site.css',
            'detour out of the storage' => 'fileadmin/../uploads/other.css',
            'uploads' => 'uploads/other.css',
            'typo3temp' => 'typo3temp/assets/generated.css',
            'private storage' => 'FAL:2:/private.css',
            'path of the private storage' => 'private/private.css',
            'fallback storage' => 'FAL:0:/uploads/other.css',
            'unknown storage' => 'FAL:9:/site.css',
            'version' => 'fileadmin/site.css?v=1',
            'upper case' => 'Fileadmin/site.css',
        ];
        foreach ($paths as $name => $path) {
            yield 'includes: ' . $name => self::scenario([
                'page.includeCSS.a = ' . $path,
                'page.includeCSSLibs.a = ' . $path,
                'page.includeJS.a = ' . $path,
                'page.includeJSLibs.a = ' . $path,
                'page.includeJSFooter.a = ' . $path,
                'page.includeJSFooterlibs.a = ' . $path,
            ], in_array($name, ['private storage'], true) ? '' : 'Content');
            yield 'icon: ' . $name => self::scenario(['page.shortcutIcon = ' . $path], 'Content');
            foreach ([
                'asset' => '<f:asset.css identifier="a" href="%s" /><f:asset.script identifier="b" src="%s" />',
                'inline asset' => '<f:asset.css identifier="a" href="%s" inline="1" />',
                'resource' => '<f:uri.resource resource="{f:resource(identifier: \'%s\')}" />',
                'path' => '<f:uri.resource path="%s" />',
            ] as $type => $template) {
                yield $type . ': ' . $name => self::scenario(self::fluid(str_replace('%s', $path, $template)));
            }
        }
        yield 'includes with options' => self::scenario([
            'page.includeCSS.a = fileadmin/site.css',
            'page.includeCSS.a.media = print',
            'page.includeCSS.a.inline = 1',
            'page.includeCSS.b = fileadmin/theme/more.css',
            'page.includeCSS.b.inline = 1',
            'page.includeCSS.c = fileadmin/theme/more.css',
            'page.includeCSS.c.alternate = 1',
            'page.includeCSS.c.title = More',
            'page.includeCSS.c.data-x = 1',
            'page.includeJS.a = fileadmin/site.js',
            'page.includeJS.a.async = 1',
            'page.includeJS.a.type = module',
            'page.includeJS.b = fileadmin/site.js',
            'page.includeJS.b.integrity = sha256-x',
            'page.includeJSFooter.a = fileadmin/site.js',
            'page.includeJSFooter.a.defer = 1',
        ], 'more.css');
        yield 'icons' => self::scenario(['page.shortcutIcon = fileadmin/icon.png'], 'icon.png');
        yield 'svg icon' => self::scenario(['page.shortcutIcon = fileadmin/logo.svg'], 'image/svg+xml');
        foreach (['', '/', 'auto', 'https://cdn.example/'] as $prefix) {
            yield 'absRefPrefix "' . $prefix . '"' => self::scenario([
                'config.absRefPrefix = ' . $prefix,
                'page.includeCSS.a = fileadmin/site.css',
                'page.shortcutIcon = fileadmin/icon.png',
                ...self::fluid('<f:asset.script identifier="b" src="fileadmin/site.js" />', '<f:uri.resource resource="{f:resource(identifier: \'fileadmin/logo.svg\')}" absolute="1" />', '<f:uri.resource resource="{f:resource(identifier: \'fileadmin/logo.svg\')}" useCacheBusting="0" />'),
            ], 'site.css');
        }
        yield 'absolute addresses' => self::scenario(['config.forceAbsoluteUrls = 1', 'page.includeCSS.a = fileadmin/site.css', 'page.shortcutIcon = fileadmin/icon.png'], 'http://website.local/fileadmin/site.css');
        yield 'no cache' => self::scenario(['config.no_cache = 1', 'page.includeCSS.a = fileadmin/site.css', 'page.includeJS.a = fileadmin/site.js'], 'site.css');
        yield 'uncached content' => self::scenario(['page.10 = COA_INT', 'page.10.10 = FLUIDTEMPLATE', 'page.10.10.template = TEXT', 'page.10.10.template.value = <f:asset.css identifier="a" href="fileadmin/site.css" />'], 'site.css');
        yield 'versions in file names' => self::scenario(['page.includeCSS.a = fileadmin/site.css', 'page.includeCSS.b = uploads/other.css'], 'site.css', ['FE' => ['versionNumberInFilename' => true]]);
        yield 'default storage that is not public' => self::scenario(['page.includeCSS.a = fileadmin/site.css', 'page.shortcutIcon = fileadmin/icon.png', 'page.includeCSS.b = fileadmin/site.css', 'page.includeCSS.b.inline = 1'], '', [], ['UPDATE sys_file_storage SET is_public = 0 WHERE uid = 1']);
        yield 'default storage that is offline' => self::scenario(['page.includeCSS.a = fileadmin/site.css', 'page.shortcutIcon = fileadmin/icon.png'], '', [], ['UPDATE sys_file_storage SET is_online = 0 WHERE uid = 1']);
        yield 'no storage' => self::scenario(['page.includeCSS.a = fileadmin/site.css', 'page.shortcutIcon = fileadmin/icon.png'], 'Content', [], ['DELETE FROM sys_file_storage WHERE uid = 1']);
    }

    protected function setUp(): void
    {
        parent::setUp();
        foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator(__DIR__ . '/Extensions/rust_oracle_files', \FilesystemIterator::SKIP_DOTS)) as $file) {
            touch($file->getPathname(), self::MTIME);
        }
        clearstatcache();
    }

    protected function provideFiles(): void
    {
        $this->createWrappers(self::PROCESSOR_PATH);
        foreach (['/typo3temp/assets/_processed_', '/typo3temp/assets/images'] as $directory) {
            GeneralUtility::rmdir($this->instancePath . $directory, true);
        }
        GeneralUtility::rmdir($this->instancePath . '/private', true);
        foreach (self::FILES as $name => $content) {
            $path = $this->instancePath . '/' . $name;
            GeneralUtility::mkdir_deep(dirname($path));
            file_put_contents($path, $content);
            touch($path, self::MTIME);
        }
    }

    protected function providedFiles(): array
    {
        $files = [];
        foreach (self::FILES as $name => $content) {
            $files[$name] = ['content' => base64_encode($content), 'mtime' => self::MTIME];
        }
        return ['files' => $files, 'executions' => $this->executions(self::PROCESSOR_PATH)];
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['mtime'] = self::MTIME;
        $icon = rtrim(ORIGINAL_ROOT, '/') . '/typo3/sysext/core/Resources/Public/Icons/Extension.svg';
        $environment['mtimes'][$icon] = filemtime($icon);
        $environment['confVars']['GFX'] = $GLOBALS['TYPO3_CONF_VARS']['GFX'];
        return $environment;
    }

    protected function observedTables(): array
    {
        $rows = fn(string $table): array => $this->connection()->executeQuery('SELECT * FROM ' . $table . ' ORDER BY uid')->fetchAllAssociative();
        $processed = [];
        $directory = $this->instancePath . '/typo3temp/assets/_processed_';
        if (is_dir($directory)) {
            foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS)) as $file) {
                $processed[] = substr($file->getPathname(), strlen($directory) + 1) . ' ' . sha1_file($file->getPathname());
            }
            sort($processed);
        }
        return parent::observedTables() + [
            // A request may write in several seconds, and files are as old as the recording
            'sys_file' => array_map(static fn(array $file): array => [
                'creation_date' => null,
                'tstamp' => $file['tstamp'] > self::MTIME ? 'now' : $file['tstamp'],
                'last_indexed' => $file['last_indexed'] > self::MTIME ? 'now' : $file['last_indexed'],
            ] + $file, $rows('sys_file')),
            'sys_file_metadata' => $rows('sys_file_metadata'),
            'sys_file_processedfile' => $rows('sys_file_processedfile'),
            'processed' => $processed,
        ];
    }

    protected function assertRecorded(array $steps): void
    {
        foreach ($steps as $step) {
            self::assertStringContainsString($this->expected, $step['response']['body']);
        }
    }
}
