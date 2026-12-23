<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use Symfony\Component\Yaml\Yaml;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\DataHandling\DataHandler;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Resource\ResourceFactory;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Impexp\Utility\ImportExportUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequest;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records complete frontend responses of a site with the set `typo3/theme-camino` and the
 * distribution of EXT:theme_camino, imported by EXT:impexp like the distribution import of the
 * setup: all pages, all site settings, translations, additional pages with every content type and
 * option the templates of the theme distinguish, and the instances of the theme's own tests.
 *
 * Every scenario requests its URLs one after the other on the same instance. ImageMagick runs
 * through wrapper scripts as in ContentRenderingOracleTest; equal outputs are stored once.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/CaminoOracleTest.php
 */
final class CaminoOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
        'DE' => ['id' => 1, 'title' => 'German', 'locale' => 'de_DE.UTF8'],
        'FR' => ['id' => 2, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
    ];

    protected array $coreExtensionsToLoad = ['impexp', 'filemetadata', 'theme_camino'];

    private const MTIME = 1733300000;
    private const BASE = 'https://camino.example';
    private const BINARIES = ['gm', 'convert', 'identify', 'composite'];
    /** The wrappers of the binaries; the configuration of sub requests is read from files. */
    private const PROCESSOR_PATH = '/tmp/typo3-camino-oracle-processor/';
    private const THEME = 'typo3/sysext/theme_camino/';

    protected array $configurationToUseInTestInstance = [
        'GFX' => [
            'processor' => 'ImageMagick',
            'processor_path' => self::PROCESSOR_PATH,
        ],
    ];

    /** Files besides those of the distribution by name in `fileadmin/oracle/`. */
    private const FILES = [
        'photo.jpg' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/kasper-skarhoj1.jpg',
        'logo.png' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/typo3-logo.png',
        'small.gif' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.gif',
        'drawing.svg' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/ViewHelperImages/ImageViewHelperTest2.svg',
        'movie.mp4' => 'typo3/sysext/fluid/Tests/Functional/Fixtures/ViewHelpers/Link/FileViewHelper/Folders/fileadmin/user_upload/example.mp4',
        'clip.youtube' => ['content' => "dQw4w9WgXcQ\n"],
        'talk.vimeo' => ['content' => "143018597/abcdef1234\n"],
    ];

    /** Width and height in the metadata of the files. */
    private const DIMENSIONS = [
        'photo.jpg' => [220, 160],
        'logo.png' => [150, 43],
        'small.gif' => [80, 60],
        'drawing.svg' => [400, 300],
        'movie.mp4' => [640, 360],
    ];

    private const WEBP = 'camino/camino-frances.webp';
    private const CONFIGS = ['0', 'secondary', 'soft', 'text', 'inverted', 'inverted-secondary', 'inverted-soft', 'inverted-text', '', 'unknown'];
    private const CROP = '{"default":{"cropArea":{"x":0.1,"y":0.1,"width":0.8,"height":0.8},"selectedRatio":"NaN","focusArea":null},'
        . '"xl":{"cropArea":{"x":0,"y":0,"width":1,"height":0.5},"selectedRatio":"3:2","focusArea":null},'
        . '"sm":{"cropArea":{"x":0.25,"y":0,"width":0.5,"height":1},"selectedRatio":"4:5","focusArea":null}}';
    private const SOCIAL = [
        'mailto:info@example.com', 'tel:+49 123 45', 'https://www.linkedin.com/company/x', 'https://mastodon.social/@x',
        'https://www.facebook.com/x', 'https://www.instagram.com/x', 'https://www.youtube.com/@x', 'https://x.com/x',
        'https://twitter.com/x', 'https://www.xing.com/x', 'https://typo3.org/', 't3://page?uid=1', 't3://page?uid=9999', 'info@example.com', '',
    ];

    private static array $environment = [];
    private static array $scenarios = [];
    private static array $outputs = [];

    /** uid of the next record of the additional pages */
    private int $uid = 1000;

    public static function scenarios(): \Generator
    {
        $pages = ['/', '/camino-route-comparison', '/packing-list', '/faqs', '/imprint', '/privacy'];
        yield 'distribution' => [[], [...$pages, '/', '/footer-navigation', '/unknown']];
        foreach (['theme-caramel-cream', 'theme-ocean-breeze', 'theme-forest-mist', 'theme-violet-velvet'] as $scheme) {
            yield 'color scheme ' . $scheme => [['colorScheme' => $scheme], ['/', '/imprint']];
        }
        yield 'fixed header' => [['header' => ['fixedPosition' => true]], ['/', '/imprint', '/faqs']];
        foreach (['none', 'OneButtonTwoOptions', 'OneButtonThreeOptions', 'TwoButtons', 'ThreeButtons'] as $type) {
            yield 'toggle ' . $type => [['darkLightToggle' => ['type' => $type]], ['/imprint', '/faqs', '/imprint']];
        }
        yield 'everything set' => [
            ['colorScheme' => 'theme-ocean-breeze', 'header' => ['fixedPosition' => true], 'darkLightToggle' => ['type' => 'ThreeButtons']],
            $pages,
        ];
        yield 'languages' => [
            ['darkLightToggle' => ['type' => 'TwoButtons']],
            ['/', '/de/', '/de/routenvergleich', '/camino-route-comparison', '/de/faqs', '/faqs', '/de/impressum', '/fr/', '/fr/imprint', '/imprint'],
            'translate',
        ];
        yield 'heroes' => [[], ['/heroes', '/heroes/small', '/heroes/text-only'], 'provideHeroes'];
        yield 'texts' => [[], ['/texts', '/texts/images', '/texts/media'], 'provideTexts'];
        yield 'teasers' => [[], ['/teasers', '/teasers/grids', '/teasers/icons', '/teasers/start'], 'provideTeasers'];
        yield 'people' => [[], ['/people', '/people/sidebar'], 'providePeople'];
        yield 'links' => [[], ['/links', '/links/child', '/links/child/grandchild'], 'provideLinks'];
        yield 'pages' => [[], ['/generic', '/no-layout', '/unknown-layout', '/menu', '/menu/second', '/menu/second/third'], 'providePages'];
        yield 'shortcut icons' => [[], ['/icon-1', '/icon-2', '/icon-3', '/icon-4', '/icon-5', '/icon-6', '/icon-1'], 'provideShortcutIcons'];
        yield 'logo' => [[], ['/', '/imprint'], 'provideLogo'];
        yield 'vector logo' => [[], ['/', '/imprint'], 'provideVectorLogo'];
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $settings, array $paths, ?string $provider = null): void
    {
        $this->importCSVDataSet(__DIR__ . '/../../../typo3/sysext/core/Tests/Functional/Fixtures/be_users.csv');
        $GLOBALS['BE_USER'] = $this->setUpBackendUser(1);
        $GLOBALS['LANG'] = $this->get(LanguageServiceFactory::class)->create('en');
        $languages = [$this->buildDefaultLanguageConfiguration('EN', '/')];
        if ($provider === 'translate') {
            $languages[] = array_replace($this->buildLanguageConfiguration('DE', '/de/', ['EN']), ['navigationTitle' => 'Deutsch', 'hreflang' => 'de-DE']);
            $languages[] = $this->buildLanguageConfiguration('FR', '/fr/', [], 'strict');
        }
        $this->provideStorage();
        $this->importDistribution();
        $this->writeSiteConfiguration('camino', $this->buildSiteConfiguration(1, self::BASE . '/'), $languages, [], ['typo3/theme-camino']);
        if ($settings !== []) {
            GeneralUtility::writeFile(
                $this->instancePath . '/typo3conf/sites/camino/settings.yaml',
                Yaml::dump(['camino' => $settings], 99, 2)
            );
        }
        if ($provider !== null) {
            $this->$provider();
        }
        unset($GLOBALS['BE_USER'], $GLOBALS['LANG']);
        $this->recordRequests($paths);
    }

    public static function upstreamScenarios(): \Generator
    {
        $fixtures = 'EXT:theme_camino/Tests/Functional/Fixtures/TypoScript/';
        foreach (['', 'none', 'OneButtonTwoOptions', 'OneButtonThreeOptions', 'TwoButtons', 'ThreeButtons'] as $type) {
            $settings = $type === '' ? [] : ['camino' => ['darkLightToggle' => ['type' => $type]]];
            yield 'upstream color mode ' . $type => [$settings, $fixtures . 'LanguageNavigationRendering.typoscript', false];
        }
        yield 'upstream language navigation' => [['camino' => ['header' => ['fixedPosition' => false]]], $fixtures . 'LanguageNavigationRendering.typoscript', true];
        yield 'upstream textpic' => [[], $fixtures . 'TextpicRendering.typoscript', false];
    }

    /**
     * The instances of the theme's own functional tests: TypoScript of a template record.
     */
    #[DataProvider('upstreamScenarios')]
    #[Test]
    public function recordUpstream(array $settings, string $typoScript, bool $german): void
    {
        $root = rtrim(ORIGINAL_ROOT, '/') . '/';
        $fixtures = $root . self::THEME . 'Tests/Functional/Fixtures/';
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin');
        $this->importCSVDataSet($fixtures . 'pages.csv');
        if (str_contains($typoScript, 'Textpic')) {
            $this->importCSVDataSet($fixtures . 'TextpicRendering.csv');
            $this->provideStorage();
            GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin/user_upload');
            foreach ([1, 2] as $number) {
                $file = $this->instancePath . '/fileadmin/user_upload/FALImageViewHelperTest' . $number . '.svg';
                copy($root . 'typo3/sysext/frontend/Tests/Functional/Fixtures/ViewHelperImages/ImageViewHelperTest' . $number . '.svg', $file);
                touch($file, self::MTIME);
            }
        }
        $this->setUpFrontendRootPage(1, ['EXT:theme_camino/Configuration/Sets/camino/setup.typoscript', $typoScript]);
        $languages = [$this->buildDefaultLanguageConfiguration('EN', '/')];
        if ($german) {
            $languages[] = $this->buildLanguageConfiguration('DE', '/de/', [], 'free');
        }
        $this->writeSiteConfiguration(
            'camino',
            $this->buildSiteConfiguration(1, self::BASE . '/') + ($settings === [] ? [] : ['settings' => $settings]),
            $languages,
        );
        $this->recordRequests($german ? ['/', '/de/', '/subpage'] : ['/']);
    }

    private function recordRequests(array $paths): void
    {
        $this->get(CacheManager::class)->flushCaches();
        $this->createWrappers();
        $scenario = [
            'database' => $this->databaseContents(),
            'sites' => $this->siteFiles(),
            'files' => $this->fileList(),
            'requests' => [],
        ];
        $executed = 0;
        foreach ($paths as $path) {
            try {
                $response = $this->executeFrontendSubRequest(new InternalRequest(self::BASE . $path));
                $result = [
                    'status' => $response->getStatusCode(),
                    'headers' => (object)$response->getHeaders(),
                    'body' => (string)$response->getBody(),
                ];
            } catch (\Throwable $exception) {
                $result = ['exception' => $exception->getCode(), 'class' => $exception::class, 'message' => $exception->getMessage()];
            }
            $executions = $this->executions();
            $scenario['requests'][] = [
                'url' => self::BASE . $path,
                'execTime' => $GLOBALS['EXEC_TIME'],
                'simAccessTime' => $GLOBALS['SIM_ACCESS_TIME'],
                'executions' => array_slice($executions, $executed),
                'response' => $result,
            ];
            $executed = count($executions);
        }
        // The processed files; identifiers of SVG files, which run no command, are recorded, too
        $scenario['processed'] = array_map(
            static fn(array $row): array => array_diff_key($row, array_flip(['uid', 'tstamp', 'crdate'])),
            $this->rows('sys_file_processedfile')
        );
        self::$scenarios[$this->dataName()] = $scenario;
        self::$environment = $this->environment();
        self::assertCount(count($paths), $scenario['requests']);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'outputs' => self::$outputs, 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/camino.json', $json . "\n");
    }

    /**
     * What ImportContentOnPackageInitialization does for the package of the distribution.
     */
    private function importDistribution(): void
    {
        $import = $this->get(ImportExportUtility::class);
        $import->importT3DFile($this->get(PackageManager::class)->getPackage('theme_camino')->getPackagePath() . 'Initialisation/data.xml', 0);
        self::assertFalse($import->getImport()->hasErrors(), implode("\n", $import->getImport()->getErrorLog()));
    }

    private function provideStorage(): void
    {
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin');
        // A storage of its own: StorageRepository would otherwise create one and probe the case
        // sensitivity of the file system; no metadata extraction (online media would go online)
        $this->insert('sys_file_storage', [
            'uid' => 1,
            'name' => 'fileadmin',
            'driver' => 'Local',
            'configuration' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF">'
                . '<field index="basePath"><value index="vDEF">fileadmin/</value></field>'
                . '<field index="pathType"><value index="vDEF">relative</value></field>'
                . '<field index="caseSensitive"><value index="vDEF">1</value></field>'
                . '</language></sheet></data></T3FlexForms>',
            'is_default' => 1,
            'is_browsable' => 1,
            'is_public' => 1,
            'is_writable' => 1,
            'is_online' => 1,
            'auto_extract_metadata' => 0,
        ]);
    }

    private function insert(string $table, array $fields): int
    {
        $fields += ['uid' => $this->uid++, 'pid' => 0];
        $this->get(ConnectionPool::class)->getConnectionForTable($table)->insert($table, $fields);
        return $fields['uid'];
    }

    private function page(string $slug, array $fields = [], int $pid = 1): int
    {
        return $this->insert('pages', $fields + [
            'pid' => $pid,
            'title' => ucfirst(basename($slug)),
            'slug' => $slug,
            'doktype' => 1,
            'sorting' => $this->uid * 16,
            'backend_layout' => 'pagets__CaminoContentpage',
        ]);
    }

    /**
     * A content element: `files` are names of `fileadmin/` files or lists of a name and the
     * fields of the reference, `items` rows of `tx_themecamino_list_item`.
     */
    private function element(int $pid, string $type, array $fields = [], array $files = [], array $items = []): int
    {
        $uid = $this->insert('tt_content', $fields + [
            'pid' => $pid,
            'CType' => $type,
            'sorting' => $this->uid * 16,
            'colPos' => str_starts_with($type, 'camino_hero') ? 2 : 0,
            'header' => 'Element ' . $this->uid,
            'image' => count($files),
            'tx_themecamino_list_elements' => count($items),
        ]);
        $this->references($pid, 'tt_content', 'image', $uid, $files);
        foreach ($items as $position => $item) {
            $images = $item['files'] ?? [];
            unset($item['files']);
            $itemUid = $this->insert('tx_themecamino_list_item', $item + [
                'pid' => $pid,
                'uid_foreign' => $uid,
                'tablename' => 'tt_content',
                'fieldname' => 'tx_themecamino_list_elements',
                'sorting_foreign' => $position + 1,
                'images' => count($images),
            ]);
            $this->references($pid, 'tx_themecamino_list_item', 'images', $itemUid, $images);
        }
        return $uid;
    }

    private function references(int $pid, string $table, string $field, int $uid, array $files): void
    {
        foreach ($files as $position => $file) {
            [$name, $fields] = is_array($file) ? $file : [$file, []];
            $this->insert('sys_file_reference', $fields + [
                'pid' => $pid,
                'uid_local' => $this->get(ResourceFactory::class)->retrieveFileOrFolderObject('fileadmin/' . $name)->getUid(),
                'uid_foreign' => $uid,
                'tablenames' => $table,
                'fieldname' => $field,
                'sorting_foreign' => $position + 1,
            ]);
        }
    }

    private function provideOracleFiles(): void
    {
        $directory = $this->instancePath . '/fileadmin/oracle/';
        GeneralUtility::mkdir_deep($directory);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_metadata');
        foreach (self::FILES as $name => $source) {
            if (is_array($source)) {
                file_put_contents($directory . $name, $source['content']);
            } else {
                copy(rtrim(ORIGINAL_ROOT, '/') . '/' . $source, $directory . $name);
            }
            touch($directory . $name, self::MTIME);
            $uid = $this->get(ResourceFactory::class)->retrieveFileOrFolderObject('fileadmin/oracle/' . $name)->getUid();
            $connection->update('sys_file_metadata', [
                'title' => 'Title of ' . $name,
                'alternative' => $name === 'logo.png' ? '' : 'Alternative of ' . $name,
                'description' => $name === 'photo.jpg' ? "A <photo>\nof the metadata" : '',
                'width' => self::DIMENSIONS[$name][0] ?? 0,
                'height' => self::DIMENSIONS[$name][1] ?? 0,
            ], ['file' => $uid]);
        }
    }

    private function provideHeroes(): void
    {
        $this->provideOracleFiles();
        $link = ['tx_themecamino_link' => 't3://page?uid=1', 'tx_themecamino_link_label' => 'Read & go', 'tx_themecamino_link_icon' => 'arrow-right'];
        $page = $this->page('/heroes', ['backend_layout' => 'pagets__CaminoStartpage']);
        foreach (['/heroes' => 'camino_hero', '/heroes/small' => 'camino_hero_small', '/heroes/text-only' => 'camino_hero_text_only'] as $slug => $type) {
            $pid = $slug === '/heroes' ? $page : $this->page($slug, [], $page);
            foreach (self::CONFIGS as $config) {
                $this->element($pid, $type, ['tx_themecamino_link_config' => $config, 'subheader' => 'Config ' . $config] + $link);
            }
            foreach ([0, 1, 2, 3, 4, 5, 6, 100] as $layout) {
                $this->element($pid, $type, ['header_layout' => $layout, 'subheader' => 'Layout ' . $layout, 'tx_themecamino_header_style' => $layout % 3]);
            }
            $this->element($pid, $type, ['subheader' => 'WebP <1>'], [[self::WEBP, ['crop' => self::CROP, 'alternative' => 'Own "alternative"', 'title' => 'Own title']]]);
            $this->element($pid, $type, $link, ['oracle/photo.jpg', 'oracle/logo.png']);
            $this->element($pid, $type, ['header' => ''], ['oracle/small.gif']);
            $this->element($pid, $type, ['tx_themecamino_link_label' => 'Label without link'], ['oracle/drawing.svg']);
            $this->element($pid, $type, ['tx_themecamino_link' => 'https://typo3.org/ _blank - "A title"', 'header' => "Two\nlines & <b>more</b>"], [[self::WEBP, ['hidden' => 1]]]);
            $this->element($pid, $type, ['tx_themecamino_link' => 't3://page?uid=9999', 'tx_themecamino_link_label' => 'Broken']);
            $this->element($pid, $type, ['hidden' => 1]);
        }
    }

    private function provideTexts(): void
    {
        $this->provideOracleFiles();
        $text = "<p>A paragraph with <strong>bold</strong> text, <a href=\"t3://page?uid=1\">a page</a>, <a href=\"https://typo3.org\" target=\"_blank\" class=\"button\">a site</a> and &nbsp;.</p>\r\n"
            . "<ul>\r\n<li>One</li>\r\n<li>Two</li>\r\n</ul>\r\n<blockquote>\r\n<p>A quote</p>\r\n</blockquote>\r\n<table class=\"contenttable\"><tbody><tr><td>Cell</td></tr></tbody></table>";
        $page = $this->page('/texts');
        foreach (['default', 'bg-10', 'bg-80', 'bg-100', 'none', ''] as $frame) {
            $this->element($page, 'text', ['frame_class' => $frame, 'bodytext' => $text, 'subheader' => 'Frame ' . $frame]);
        }
        foreach ([0, 1, 2, 3, 4, 5, 6, 100] as $layout) {
            foreach ([0, 1, 2] as $style) {
                $this->element($page, 'text', ['header_layout' => $layout, 'tx_themecamino_header_style' => $style, 'subheader' => $style === 1 ? '' : 'Subheader', 'bodytext' => '']);
            }
        }
        foreach (self::CONFIGS as $config) {
            foreach (['Label', ''] as $label) {
                $this->element($page, 'text', ['tx_themecamino_link' => 't3://page?uid=1 - my-class', 'tx_themecamino_link_label' => $label, 'tx_themecamino_link_config' => $config, 'tx_themecamino_link_icon' => 'chevron', 'bodytext' => '<p>Link</p>']);
            }
        }
        $this->element($page, 'text', ['header' => '', 'bodytext' => $text]);
        $this->element($page, 'text', ['header' => '', 'bodytext' => '']);
        $this->element($page, 'text', ['tx_themecamino_link' => 'info@example.com', 'bodytext' => '<p><a href="mailto:info@example.com">Mail</a> <a href="tel:+4912345">Phone</a></p>']);
        $this->element($page, 'text', ['tx_themecamino_link' => 'tel:+4912345']);

        $images = $this->page('/texts/images', [], $page);
        foreach ([0, 8, 25, 26, 27, 28, 17, 2] as $orientation) {
            $this->element($images, 'textpic', ['imageorient' => $orientation, 'bodytext' => '<p>Orientation ' . $orientation . '</p>'], [self::WEBP]);
        }
        $this->element($images, 'textpic', ['header' => '', 'bodytext' => ''], [self::WEBP]);
        $this->element($images, 'textpic', ['bodytext' => '<p>Without image</p>']);
        $this->element($images, 'textpic', ['frame_class' => 'bg-80', 'imageorient' => 26, 'bodytext' => $text], [
            [self::WEBP, ['description' => 'The <description>', 'crop' => self::CROP]],
            'oracle/photo.jpg', 'oracle/logo.png', 'oracle/small.gif', 'oracle/drawing.svg',
        ]);

        $media = $this->page('/texts/media', [], $page);
        $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_metadata')->update(
            'sys_file_metadata',
            ['copyright' => '2026 Someone & Co.'],
            ['title' => 'Title of logo.png']
        );
        foreach ([0, 25, 27] as $orientation) {
            $this->element($media, 'textpic', ['imageorient' => $orientation, 'bodytext' => '<p>Video</p>'], [
                'oracle/movie.mp4', ['oracle/clip.youtube', ['description' => 'A clip', 'autoplay' => 1]], 'oracle/talk.vimeo', 'oracle/logo.png',
            ]);
        }
    }

    private function provideTeasers(): void
    {
        $this->provideOracleFiles();
        $link = ['tx_themecamino_link' => 't3://page?uid=1#c1', 'tx_themecamino_link_label' => 'More'];
        $page = $this->page('/teasers', ['backend_layout' => 'pagets__CaminoContentpageSidebar']);
        foreach ([0, 1] as $column) {
            foreach (['bg-10', 'bg-80', 'bg-100', 'default', ''] as $frame) {
                $this->element($page, 'camino_textteaser', ['colPos' => $column, 'frame_class' => $frame, 'header_layout' => 2, 'subheader' => 'Frame', 'bodytext' => '<p>Text <em>teaser</em></p>', 'tx_themecamino_link_config' => 'secondary'] + $link);
            }
            $this->element($page, 'camino_textteaser', ['colPos' => $column, 'header' => '', 'bodytext' => '']);
            $this->element($page, 'camino_textmedia_teaser', ['colPos' => $column, 'bodytext' => '<p>Text and media</p>', 'subheader' => 'Category', 'date' => 1766448000, 'tx_themecamino_link_icon' => 'launch'] + $link, [self::WEBP]);
            $this->element($page, 'camino_textmedia_teaser', ['colPos' => $column, 'date' => 1766448000, 'tx_themecamino_link' => 't3://page?uid=1'], ['oracle/photo.jpg']);
            $this->element($page, 'camino_textmedia_teaser', ['colPos' => $column, 'subheader' => 'Category <1>', 'tx_themecamino_link_label' => 'No link', 'bodytext' => '<p>Text</p>']);
            $this->element($page, 'camino_textmedia_teaser', ['colPos' => $column, 'header' => '', 'tx_themecamino_link' => 't3://page?uid=9999', 'tx_themecamino_link_label' => 'Broken']);
        }

        $grids = $this->page('/teasers/grids', [], $page);
        $items = [
            ['header' => 'Everything', 'text' => "Two\nlines & more", 'date' => 1766448000, 'category' => 'Category', 'link' => 't3://page?uid=1', 'link_label' => 'More', 'link_icon' => 'arrow-right', 'files' => [self::WEBP]],
            ['header' => 'Without label', 'link' => 'https://typo3.org/ _blank', 'date' => -14256000, 'files' => ['oracle/photo.jpg', 'oracle/logo.png']],
            ['header' => 'Without link', 'category' => 'Category', 'link_label' => 'Label'],
            ['header' => 'Broken link', 'link' => 't3://page?uid=9999', 'link_label' => 'Broken', 'files' => ['oracle/drawing.svg']],
            ['header' => 'Hidden', 'hidden' => 1],
            [],
        ];
        foreach (['bg-10', 'bg-80', 'bg-100', 'default'] as $layout => $frame) {
            $this->element($grids, 'camino_textmedia_teaser_grid', ['frame_class' => $frame, 'layout' => $layout, 'header_layout' => $layout, 'subheader' => 'Subheader', 'bodytext' => '<p>Intro</p>', 'tx_themecamino_link_config' => 'inverted'] + $link, [], $items);
        }
        $this->element($grids, 'camino_textmedia_teaser_grid', ['header' => ''], [], array_slice($items, 2, 1));
        $this->element($grids, 'camino_textmedia_teaser_grid', ['bodytext' => '<p>Without items</p>']);

        $icons = $this->page('/teasers/icons', [], $page);
        $identifiers = array_column($GLOBALS['TCA']['tt_content']['columns']['tx_themecamino_link_icon']['config']['items'], 'value');
        foreach ([...$identifiers, 'unknown', 'sun', 'moon', 'circle-half'] as $icon) {
            $this->element($icons, 'camino_textteaser', ['tx_themecamino_link_icon' => $icon] + $link);
            $this->element($icons, 'text', ['tx_themecamino_link_icon' => $icon, 'tx_themecamino_link_config' => 'inverted-text', 'tx_themecamino_link' => 't3://page?uid=1']);
        }
        $this->element($icons, 'camino_textmedia_teaser_grid', [], [], array_map(
            static fn(string $icon): array => ['header' => $icon, 'link' => 't3://page?uid=1', 'link_label' => $icon, 'link_icon' => $icon],
            $identifiers
        ));

        $start = $this->page('/teasers/start', ['backend_layout' => 'pagets__CaminoStartpage'], $page);
        $this->element($start, 'camino_textteaser', ['tx_themecamino_header_style' => 1, 'header_layout' => 1] + $link);
        $this->element($start, 'camino_textteaser', ['tx_themecamino_header_style' => 2, 'header_layout' => 100] + $link);
    }

    private function socialItems(): array
    {
        $items = [];
        foreach (self::SOCIAL as $link) {
            $items[] = ['link' => $link, 'link_label' => 'Label & <b>'];
            $items[] = ['link' => $link];
        }
        return $items;
    }

    private function providePeople(): void
    {
        $this->provideOracleFiles();
        $page = $this->page('/people');
        $sidebar = $this->page('/people/sidebar', ['backend_layout' => 'pagets__CaminoContentpageSidebar'], $page);
        $items = $this->socialItems();
        foreach ([[$page, 0], [$sidebar, 1], [$sidebar, 0]] as [$pid, $column]) {
            $fields = ['colPos' => $column, 'subheader' => 'Position', 'bodytext' => "A person\nwith <b>text</b>"];
            foreach (['default', 'bg-10', 'bg-80', 'bg-100'] as $frame) {
                $this->element($pid, 'camino_testimonial', ['frame_class' => $frame] + $fields, [self::WEBP]);
            }
            $this->element($pid, 'camino_testimonial', $fields);
            $this->element($pid, 'camino_testimonial', ['bodytext' => ''] + $fields, [self::WEBP]);
            $this->element($pid, 'camino_testimonial', ['header' => '', 'subheader' => ''] + $fields, ['oracle/photo.jpg']);
            $this->element($pid, 'camino_testimonial', ['header' => '', 'subheader' => ''] + $fields);
            $this->element($pid, 'camino_author', $fields, [[self::WEBP, ['crop' => self::CROP]]], $items);
            $this->element($pid, 'camino_author', ['bodytext' => ''] + $fields, ['oracle/logo.png'], array_slice($items, 0, 2));
            $this->element($pid, 'camino_author', ['bodytext' => '', 'subheader' => ''] + $fields);
            $this->element($pid, 'camino_author', ['bodytext' => '', 'header' => '', 'subheader' => ''] + $fields);
        }
    }

    private function provideLinks(): void
    {
        $page = $this->page('/links');
        $child = $this->page('/links/child', ['backend_layout' => 'pagets__CaminoContentpageSidebar'], $page);
        $grandchild = $this->page('/links/child/grandchild', ['backend_layout' => 'pagets__CaminoContentpageSidebar'], $child);
        foreach ([0, 10, 11, 12] as $column) {
            $this->element($page, 'camino_linklist', ['colPos' => $column], [], $this->socialItems());
            $this->element($page, 'camino_sociallinks', ['colPos' => $column], [], $this->socialItems());
            $this->element($page, 'camino_linklist', ['colPos' => $column]);
            $this->element($page, 'camino_sociallinks', ['colPos' => $column]);
        }
        // The columns of the footer slide
        $this->element($child, 'camino_textteaser', ['colPos' => 1, 'header' => 'Sidebar of the child']);
        $this->element($child, 'camino_linklist', ['colPos' => 13], [], [['link' => 't3://page?uid=' . $child, 'link_label' => 'Of the child']]);
        $this->element($child, 'camino_linklist', ['colPos' => 14, 'hidden' => 1], [], [['link' => 't3://page?uid=' . $child, 'link_label' => 'Hidden']]);
        $this->element($grandchild, 'text', ['bodytext' => '<p>Grandchild</p>']);
    }

    private function providePages(): void
    {
        GeneralUtility::writeFile($this->instancePath . '/typo3conf/sites/camino/setup.typoscript', <<<'TYPOSCRIPT'
            tt_content.html =< lib.contentElement
            tt_content.html {
              templateName = Generic
              20 = TEXT
              20.field = bodytext
              20.wrap = <div class="external">|</div>
            }
            tt_content.header =< lib.contentElement
            tt_content.header {
              templateName = Generic
              variables.content = TEXT
              variables.content.value = <b>Content</b>
            }
            TYPOSCRIPT);
        $generic = $this->page('/generic');
        $this->element($generic, 'html', ['bodytext' => '<i>External</i>', 'frame_class' => 'bg-10']);
        $this->element($generic, 'header', ['frame_class' => 'bg-100']);
        $page = $this->page('/no-layout', ['backend_layout' => '-1', 'nav_hide' => 1]);
        $this->element($page, 'text', ['bodytext' => '<p>Without a backend layout</p>']);
        $page = $this->page('/unknown-layout', ['backend_layout' => 'pagets__Unknown', 'title' => 'A <title> & "more"']);
        $this->element($page, 'text', ['bodytext' => '<p>With an unknown backend layout</p>']);

        $menu = $this->page('/menu', ['nav_title' => 'Navigation <title>', 'subtitle' => 'Subtitle', 'description' => 'A description']);
        $this->page('/menu/first', ['doktype' => 4, 'shortcut' => 1], $menu);
        $second = $this->page('/menu/second', [], $menu);
        $this->page('/menu/second/third', [], $second);
        $this->page('/menu/hidden', ['hidden' => 1], $menu);
        $this->page('/menu/external', ['doktype' => 3, 'link' => 'https://typo3.org/', 'target' => '_blank'], $menu);
        $this->page('/menu/spacer', ['doktype' => 199], $menu);
    }

    private function provideShortcutIcons(): void
    {
        $typoScript = '';
        foreach ([
            'EXT:theme_camino/Resources/Public/Icons/Extension.svg', 'EXT:backend/Resources/Public/Icons/favicon.ico', 'https://typo3.org/a.ico?a=1&b=2',
            'EXT:theme_camino/Resources/Public/Icons/Missing.svg', 'EXT:theme_camino/Resources/Private/Language/messages.xlf', 'EXT:unknown/icon.svg',
        ] as $index => $icon) {
            $uid = $this->page('/icon-' . ($index + 1), ['nav_hide' => 1]);
            $typoScript .= '[page["uid"] == ' . $uid . "]\npage.shortcutIcon = " . $icon . "\n[end]\n";
        }
        GeneralUtility::writeFile($this->instancePath . '/typo3conf/sites/camino/setup.typoscript', $typoScript);
    }

    private function provideLogo(): void
    {
        $this->setLogo('oracle/logo.png');
    }

    private function provideVectorLogo(): void
    {
        $this->setLogo('oracle/drawing.svg');
    }

    private function setLogo(string $file): void
    {
        $this->provideOracleFiles();
        $this->references(1, 'pages', 'tx_themecamino_logo', 1, [$file]);
        $this->get(ConnectionPool::class)->getConnectionForTable('pages')->update('pages', ['tx_themecamino_logo' => 1], ['uid' => 1]);
    }

    /**
     * Translations by the DataHandler: German for the start page and "Camino Route Comparison"
     * with all elements and "Imprint" without its elements, French for the start page only.
     */
    private function translate(): void
    {
        $uids = array_column($this->rows('pages'), 'uid', 'slug');
        $translated = [
            $uids['/'] => ['title' => 'Jakobsweg', 'hidden' => 0],
            $uids['/camino-route-comparison'] => ['title' => 'Routenvergleich', 'slug' => '/routenvergleich', 'hidden' => 0],
            $uids['/imprint'] => ['title' => 'Impressum', 'slug' => '/impressum', 'hidden' => 0],
        ];
        $this->process([], ['pages' => array_fill_keys(array_keys($translated), ['localize' => 1])]);
        $commands = [];
        foreach ($this->rows('tt_content') as $element) {
            if (in_array($element['pid'], [$uids['/'], $uids['/camino-route-comparison']], true)) {
                $commands['tt_content'][$element['uid']] = ['localize' => 1];
            }
        }
        $this->process([], $commands);
        $this->process([], ['pages' => [$uids['/'] => ['localize' => 2]]]);
        $data = [];
        foreach ($this->rows('pages') as $page) {
            if ($page['sys_language_uid'] > 0) {
                $data['pages'][$page['uid']] = $translated[$page['l10n_parent']];
            }
        }
        foreach ($this->rows('tt_content') as $element) {
            if ($element['sys_language_uid'] === 1) {
                $data['tt_content'][$element['uid']] = ['hidden' => 0, 'header' => $element['header'] === '' ? '' : 'Überschrift ' . $element['l18n_parent']];
            }
        }
        $this->process($data, []);
    }

    private function process(array $data, array $commands): void
    {
        $dataHandler = GeneralUtility::makeInstance(DataHandler::class);
        $dataHandler->start($data, $commands);
        $dataHandler->process_datamap();
        $dataHandler->process_cmdmap();
        self::assertSame([], $dataHandler->errorLog);
    }

    private function rows(string $table): array
    {
        $queryBuilder = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME)->createQueryBuilder();
        $queryBuilder->getRestrictions()->removeAll();
        return $queryBuilder->select('*')->from($table)->executeQuery()->fetchAllAssociative();
    }

    /**
     * All non-empty tables without restrictions; caches, backend users and the logs of the import
     * are left out.
     */
    private function databaseContents(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $contents = [];
        foreach ($connection->createSchemaManager()->listTableNames() as $table) {
            if (str_starts_with($table, 'cache_') || str_starts_with($table, 'be_') || in_array($table, ['sys_log', 'sys_history', 'sys_refindex'], true)) {
                continue;
            }
            $rows = $this->rows($table);
            if ($rows !== []) {
                $contents[$table] = $rows;
            }
        }
        return $contents;
    }

    /**
     * Wrappers of the binaries that log their arguments, run the real binary and keep its output.
     */
    private function createWrappers(): void
    {
        $path = self::PROCESSOR_PATH;
        GeneralUtility::rmdir($path, true);
        GeneralUtility::mkdir_deep($path . 'calls/');
        file_put_contents($path . 'counter', '0');
        $script = <<<'SH'
            #!/bin/sh
            dir=$(dirname "$0")
            name=$(basename "$0")
            n=$(cat "$dir/counter")
            echo $((n + 1)) > "$dir/counter"
            for argument in "$name" "$@"; do printf '%s\0' "$argument"; done > "$dir/calls/$n.argv"
            "/usr/bin/$name" "$@" > "$dir/calls/$n.stdout" 2> "$dir/calls/$n.stderr"
            status=$?
            echo "$status" > "$dir/calls/$n.status"
            cat "$dir/calls/$n.stdout"
            eval "last=\${$#}"
            if [ -f "$last" ]; then cp "$last" "$dir/calls/$n.out"; fi
            exit $status
            SH;
        foreach (self::BINARIES as $binary) {
            file_put_contents($path . $binary, $script . "\n");
            chmod($path . $binary, 0755);
        }
    }

    /**
     * The executions of the wrappers; the files they wrote are kept in `outputs` by their hash.
     */
    private function executions(): array
    {
        $path = self::PROCESSOR_PATH;
        $executions = [];
        $count = (int)file_get_contents($path . 'counter');
        for ($n = 0; $n < $count; $n++) {
            $output = null;
            if (is_file($path . 'calls/' . $n . '.out')) {
                $content = (string)file_get_contents($path . 'calls/' . $n . '.out');
                $output = sha1($content);
                self::$outputs[$output] = base64_encode($content);
            }
            $executions[] = [
                'argv' => explode("\0", rtrim((string)file_get_contents($path . 'calls/' . $n . '.argv'), "\0")),
                'status' => (int)trim((string)file_get_contents($path . 'calls/' . $n . '.status')),
                'stdout' => (string)file_get_contents($path . 'calls/' . $n . '.stdout'),
                'output' => $output,
            ];
        }
        return $executions;
    }

    /**
     * The files of `fileadmin/`: their source in the repository or base64 content, and the
     * modification time.
     */
    private function fileList(): array
    {
        $directory = $this->instancePath . '/fileadmin';
        if (!is_dir($directory)) {
            return [];
        }
        $root = rtrim(ORIGINAL_ROOT, '/') . '/';
        $sources = [];
        foreach (glob($root . self::THEME . 'Initialisation/data.xml.files/*') as $file) {
            $sources[sha1_file($file)] = substr($file, strlen($root));
        }
        foreach (array_filter(self::FILES, is_string(...)) as $source) {
            $sources[sha1_file($root . $source)] = $source;
        }
        $files = [];
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            $path = $file->getPathname();
            $source = $sources[sha1_file($path)] ?? null;
            $files['fileadmin' . substr($path, strlen($directory))] = ($source === null
                ? ['content' => base64_encode((string)file_get_contents($path))]
                : ['source' => $source]) + ['mtime' => filemtime($path)];
        }
        ksort($files);
        return $files;
    }

    private function siteFiles(): array
    {
        $files = [];
        $path = $this->instancePath . '/typo3conf/sites/';
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($path, \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            $files[substr($file->getPathname(), strlen($path))] = file_get_contents($file->getPathname());
        }
        ksort($files);
        return $files;
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
            ];
        }
        $schema = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME)
            ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'cache_%' AND name NOT LIKE 'sqlite_%'")
            ->fetchFirstColumn();
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'context' => (string)Environment::getContext(),
            'packages' => $packages,
            'schema' => $schema,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'BE' => [
                    'fileDenyPattern' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileDenyPattern'] ?? null,
                    'fileadminDir' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileadminDir'],
                ],
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
            ],
        ];
    }
}
