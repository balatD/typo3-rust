<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Backend\CodeEditor\CodeEditor;
use TYPO3\CMS\Backend\Module\ModuleInterface;
use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Controller\ErrorPageController;
use TYPO3\CMS\Core\Core\Bootstrap;
use TYPO3\CMS\Core\Core\ClassLoadingInformation;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\RequestId;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Error\Http\StatusException;
use TYPO3\CMS\Core\Http\Application;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\ImportMapFactory;
use TYPO3\CMS\Core\Resource\StorageRepository;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\FrameworkState;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequestContext;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records the link browser: `LinkBrowserController` (`wizard_link`) opened from the link field
 * of FormEngine and `BrowseLinksController` (`rteckeditor_wizard_browse_links`) opened from
 * CKEditor with the link handlers for pages, files, folders, URLs, email addresses, telephone
 * numbers and records, without and with a current link, the encoding of the link the JavaScript
 * sets (`link_browser_encodetypolink`), saving it, and the explanation of links in FormEngine,
 * for an administrator and an editor with restricted page and file mounts, through TYPO3's
 * `Core\Http\Application`, with the database after every request.
 *
 * Placeholders of the request templates are resolved from the responses before:
 * `{requestToken}`, `{token:<path>}`, `{location}`, `{formAction}`, `{popViewId}`,
 * `{linkPopup:<item name>}` (the URL of the link popup of a field), `{rteLink}` (the URL of the
 * link plugin of CKEditor), `{tab:<link handler>}` (the URL of a tab of the link browser),
 * `{dataUrl}` and `{filterUrl}` (of the latest configuration of the page tree).
 *
 * The bodies are written as lists of indexes of their lines (without the nonces) in `parts`,
 * the database and the files of a request only when it changed them.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/LinkBrowserOracleTest.php
 */
final class LinkBrowserOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'rte_ckeditor', 'filelist', 'setup'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust link browser',
        ],
        'GFX' => [
            'processor_enabled' => false,
        ],
        'RTE' => [
            'Presets' => [
                // link types, attributes and classes of the link browser
                'links' => 'EXT:rte_ckeditor/Configuration/RTE/Editor/LinkBrowser.yaml',
            ],
        ],
    ];

    private const PASSWORD = 'password';

    /**
     * The modification time of the files and folders the scenarios start with.
     */
    private const MTIME = 1767225600;

    private const IMAGES = 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/';

    /**
     * The files of `fileadmin/` the scenarios start with, in the order they are indexed (their
     * `sys_file` uid): content or `@<path below the repository>`.
     */
    private const FILES = [
        'fileadmin/user_upload/image.jpg' => '@' . self::IMAGES . 'file.jpg',
        'fileadmin/user_upload/notes.txt' => "Notes of the editor\n",
        'fileadmin/user_upload/sub/inner.jpg' => '@' . self::IMAGES . 'file.jpg',
        'fileadmin/documents/manual.txt' => "Manual\n",
    ];

    /**
     * The tables written after every request, with the columns and order they are compared in.
     */
    private const OBSERVED_TABLES = [
        'be_sessions' => ['*', 'ses_id'],
        'be_users' => ['uid, username, lastlogin, uc, user_settings', 'uid'],
        'sys_log' => ['*', 'uid'],
        'sys_registry' => ['*', 'uid'],
        'sys_lockedrecords' => ['*', 'uid'],
        'sys_history' => ['*', 'uid'],
        'sys_refindex' => ['*', 'hash'],
        'tt_content' => ['*', 'uid'],
        'sys_file' => ['*', 'uid'],
    ];

    private static array $environment = [];
    private static string $languageDomainCacheBust = '';
    private static array $scenarios = [];
    private static array $parts = [];
    private int $scenarioStart = 0;

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $query = static fn(array $parameters): string => http_build_query($parameters, '', '&', PHP_QUERY_RFC3986);
        $login = static fn(string $username): array => ['POST', $https . '/typo3/login?loginProvider=1433416747', ['body' => [
            'login_status' => 'login',
            'username' => $username,
            'p_field' => '',
            'userident' => self::PASSWORD,
            'loginRefresh' => '',
            '__RequestToken' => '{requestToken}',
            'commandLI' => '',
        ]]];
        $loginPage = ['GET', $https . '/typo3/login', ['compare' => false]];
        $main = ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]];
        $layout = ['GET', $https . '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&id=3', ['headers' => ['Referer' => $https . '/typo3/main'], 'compare' => false]];
        $start = static fn(string $username): array => [$loginPage, $login($username), $main, $layout];
        $fromBackend = ['headers' => ['Referer' => $https . '/typo3/main']];
        $edit = static fn(string $queryString): array => [
            'GET',
            $https . '/typo3/record/edit?token={token:/typo3/record/edit}&' . $queryString
                . '&returnUrl=%2Ftypo3%2Fmodule%2Fweb%2Flayout%3Ftoken%3D{token:/typo3/module/web/layout}%26id%3D3',
            $fromBackend,
        ];
        $follow = ['GET', $https . '{location}', $fromBackend];
        $submit = static fn(array $body): array => ['POST', $https . '{formAction}', $fromBackend + ['body' => $body + [
            '_savedok' => '1',
            'doSave' => '1',
            'returnUrl' => '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&id=3',
            'popViewId' => '{popViewId}',
            'closeDoc' => '0',
            'returnNewPageId' => '0',
        ]]];
        // the modal the link popup of FormEngine opens
        $popup = static fn(string $field, string $value = '', string $more = ''): array => [
            'GET',
            $https . '{linkPopup:' . $field . '}&P[currentValue]=' . rawurlencode($value) . '&P[currentSelectedValues]=' . rawurlencode($value) . $more,
            $fromBackend,
        ];
        // the modal the link plugin of CKEditor opens
        $rte = static fn(array $link = [], string $more = ''): array => [
            'GET',
            $https . '{rteLink}&&contentsLanguage=en&editorId=123' . ($link !== [] ? '&' . $query(['P' => ['curUrl' => $link]]) : '') . $more,
            $fromBackend,
        ];
        $tab = static fn(string $handler, string $more = ''): array => ['GET', $https . '{tab:' . $handler . '}' . $more, $fromBackend];
        $wizard = static fn(array $parameters): array => [
            'GET',
            $https . '/typo3/wizard/link/browse?token={token:/typo3/wizard/link/browse}&' . $query($parameters),
            $fromBackend,
        ];
        $browseLinks = static fn(array $parameters): array => [
            'GET',
            $https . '/typo3/rte/wizard/browselinks?token={token:/typo3/rte/wizard/browselinks}&' . $query($parameters),
            $fromBackend,
        ];
        $encode = static fn(array $parameters): array => [
            'GET',
            $https . '/typo3/ajax/link-browser/encode-typolink?token={token:/typo3/ajax/link-browser/encode-typolink}&' . $query($parameters),
        ];

        // the page tree of the tabs for pages and records
        $treeConfiguration = static fn(string $more = ''): array => [
            'GET',
            $https . '/typo3/ajax/browser/page/tree/fetchConfiguration?token={token:/typo3/ajax/browser/page/tree/fetchConfiguration}' . $more,
        ];
        $tree = static fn(string $url, string $more = ''): array => ['GET', $https . '{' . $url . '}' . $more];

        $headerLink = 'data[tt_content][1][header_link]';
        $parameters = ['table' => 'tt_content', 'uid' => '1', 'pid' => '3', 'itemName' => $headerLink];
        $richtext = ['table' => 'tt_content', 'uid' => '1', 'fieldName' => 'bodytext', 'recordType' => 'text', 'pid' => '3', 'richtextConfigurationName' => 'links'];
        $uploads = '&expandFolder=' . rawurlencode('1:/user_upload/');

        $formSteps = [
            // a new link: every tab, the content of the tabs the trees and lists load
            $edit('edit%5Btt_content%5D%5B1%5D=edit'),
            $popup($headerLink),
            $tab('page', '&expandPage=3'),
            $tab('page', '&expandPage=4&contentOnly=1'),
            $tab('page', '&expandPage=5'),
            $tab('page', '&expandPage=1'),
            $tab('file'),
            $tab('file', $uploads),
            $tab('file', $uploads . '&contentOnly=1&viewMode=list&sortField=size&sortDirection=desc'),
            $tab('file', $uploads . '&viewMode=tiles&displayThumbs=0'),
            $tab('file', $uploads . '&searchTerm=image'),
            $tab('file', '&displayThumbs=1'),
            $tab('file', '&expandFolder=' . rawurlencode('1:/documents/')),
            $tab('file', '&expandFolder=' . rawurlencode('1:/missing/')),
            $tab('folder'),
            $tab('folder', $uploads),
            $tab('url'),
            $tab('email'),
            $tab('telephone'),
            $tab('category'),
            $tab('content'),
            $tab('content', '&expandPage=4'),
            $tab('content', '&expandPage=4&contentOnly=1&searchTerm=Email&search_levels=1'),
            $tab('pages', '&expandPage=3'),
            $treeConfiguration(),
            $tree('dataUrl'),
            $tree('filterUrl', '&q=Sub'),
            $treeConfiguration('&alternativeEntryPoints=3,5'),
            $tree('dataUrl'),
            $tree('dataUrl', '&parent=3&mount=3&depth=0'),
            $tree('filterUrl', '&q=Rec'),
            $treeConfiguration('&alternativeEntryPoints=6'),
            $tree('dataUrl'),
            // the link the JavaScript sets
            $encode(['url' => 't3://page?uid=4#5', 'target' => '_blank', 'title' => 'My "title"', 'class' => '', 'params' => '&a=1', 'rel' => '']),
            $encode(['url' => 't3://file?uid=1', 'target' => '', 'title' => '', 'class' => 'one two', 'download' => 'image.jpg']),
            $encode(['url' => 'https://example.com/']),
            $encode(['title' => 'Without URL']),
            $submit(['data' => ['tt_content' => ['1' => ['header_link' => 't3://page?uid=4#5 _blank - "My \\"title\\"" &a=1']]]]),
            $follow,
        ];
        $currentSteps = [
            // current links
            $popup($headerLink, 't3://page?uid=4#5 _blank - "My \\"title\\"" &a=1 nofollow'),
            $tab('url'),
            $popup($headerLink, 't3://page?uid=4'),
            $popup($headerLink, 't3://page?uid=1'),
            $popup($headerLink, 't3://page?uid=6'),
            $popup($headerLink, 't3://page?uid=999'),
            $popup($headerLink, 't3://page?uid=current#7'),
            $popup($headerLink, 't3://file?uid=1 - - - - - image.jpg'),
            $popup($headerLink, 't3://file?uid=3', '&viewMode=list'),
            $popup($headerLink, 't3://file?uid=4', '&viewMode=tiles'),
            $popup($headerLink, 't3://file?uid=4', '&act=url'),
            $popup($headerLink, 't3://file?uid=999'),
            $popup($headerLink, 't3://folder?storage=1&identifier=%2Fuser_upload%2Fsub%2F'),
            $popup($headerLink, 't3://folder?storage=1&identifier=%2Fdocuments%2F'),
            $popup($headerLink, 'https://example.com/?a=1&b=2 _top button "The <title>"'),
            $popup($headerLink, 'www.example.com'),
            $popup($headerLink, 'mailto:info@example.com?subject=Hello%20World&cc=cc@example.com&bcc=bcc@example.com&body=The%20body'),
            $popup($headerLink, 'info@example.com'),
            $popup($headerLink, 'tel:+49201123 - - Call'),
            $popup($headerLink, 't3://record?identifier=category&uid=2'),
            $popup($headerLink, 't3://record?identifier=category&uid=99'),
            $popup($headerLink, 't3://record?identifier=content&uid=5 - - "Own title"'),
            $popup($headerLink, 't3://record?identifier=other&uid=1'),
            $popup($headerLink, 't3://unknown?uid=1'),
            // the explanation of links
            $edit('edit%5Btt_content%5D%5B2,3,5,6,7,8,9,10,11%5D=edit&columnsOnly%5Btt_content%5D%5B0%5D=header_link'),
            $edit('edit%5Btt_content%5D%5B12,13,14,15,16,17%5D=edit&columnsOnly%5Btt_content%5D%5B0%5D=header_link'),
            $edit('edit%5Btt_content%5D%5B4%5D=edit'),
            $popup('data[tt_content][4][header_link]', 't3://page?uid=1'),
        ];
        $optionSteps = [
            // the configuration of link fields and of page TSconfig
            $wizard(['P' => $parameters + ['params' => ['allowedTypes' => 'url,file', 'allowedOptions' => 'title,class', 'allowedFileExtensions' => 'jpg,png']]]),
            $wizard(['act' => 'file', 'expandFolder' => '1:/user_upload/', 'P' => $parameters + ['params' => ['allowedTypes' => 'url,file', 'allowedOptions' => 'title,class', 'allowedFileExtensions' => 'jpg,png']]]),
            $wizard(['act' => 'page', 'P' => $parameters + ['params' => ['blindLinkOptions' => 'page,file,folder', 'blindLinkFields' => 'target,class']]]),
            $wizard(['act' => 'email', 'P' => $parameters + ['params' => ['allowedOptions' => 'title,subject,body']]]),
            $wizard(['act' => 'url', 'linkAttributes' => ['target' => '_self', 'title' => 'Title <1>', 'class' => 'own', 'rel' => 'me'], 'P' => $parameters]),
            $wizard(['P' => ['table' => 'tt_content', 'uid' => '5', 'pid' => '4', 'itemName' => 'data[tt_content][5][header_link]']]),
            $wizard(['P' => ['table' => 'tt_content', 'uid' => '5', 'itemName' => 'data[tt_content][5][header_link]']]),
            $wizard(['P' => ['table' => 'pages', 'uid' => '4', 'pid' => '3', 'itemName' => 'data[pages][4][url]']]),
            $wizard(['P' => $parameters + ['fieldChangeFunc' => ['TBE_EDITOR_fieldChanged' => ['name' => 'typo3-backend-form-update-value']], 'fieldChangeFuncHash' => '0000000000000000000000000000000000000000']]),
            $wizard(['P' => ['pid' => '7'] + $parameters]),
            $wizard(['P' => ['pid' => '8'] + $parameters]),
            $wizard(['P' => ['pid' => '9'] + $parameters]),
        ];
        $richtextSteps = [
            // the link plugin of CKEditor with the preset of the field
            $edit('edit%5Btt_content%5D%5B1%5D=edit'),
            $rte(),
            $tab('file', $uploads),
            $tab('url'),
            $tab('category'),
            $rte(['url' => 't3://page?uid=4#5', 'target' => '_blank', 'title' => 'Sub', 'class' => 'customPageCssClass']),
            $tab('page', '&expandPage=3'),
            $tab('email'),
            $rte(['url' => 't3://page?uid=4&type=1&foo=bar']),
            $rte(['url' => 't3://file?uid=1']),
            $rte(['url' => 't3://folder?storage=1&identifier=%2Fuser_upload%2F']),
            $rte(['url' => 'https://example.com/', 'target' => '_blank']),
            $rte(['url' => 'mailto:info@example.com?subject=Hello']),
            $rte(['url' => 'tel:+49201123']),
            $rte(['url' => 't3://record?identifier=category&uid=1']),
            $rte(['url' => 't3://unknown?uid=1']),
            // a preset with link types, attributes and classes
            $edit('edit%5Btt_content%5D%5B5%5D=edit'),
            $rte(),
            $browseLinks(['contentsLanguage' => 'en', 'editorId' => '123', 'P' => $richtext]),
            $tab('url'),
            $tab('file', $uploads),
            $tab('email'),
            $browseLinks(['contentsLanguage' => 'de', 'editorId' => '123', 'P' => $richtext + ['curUrl' => ['url' => 't3://page?uid=4&foo=bar', 'class' => 'globalCss1', 'rel' => 'nofollow', 'target' => '_top']]]),
            $browseLinks(['contentsLanguage' => 'en', 'editorId' => '123', 'P' => $richtext + ['curUrl' => ['url' => 'https://example.com/', 'class' => 'customPageCssClass']]]),
            $browseLinks(['contentsLanguage' => 'en', 'editorId' => '123', 'P' => $richtext + ['curUrl' => ['url' => 'https://example.com/', 'class' => 'unknown "class"']]]),
            $tab('page', '&expandPage=4'),
            $submit(['data' => ['tt_content' => ['1' => ['bodytext' => '<p>A <a href="t3://file?uid=1" target="_blank" title="Image">file</a>, a <a href="t3://record?identifier=category&amp;uid=1">record</a> and a <a href="https://example.com/">site</a>.</p>']]]]),
            $follow,
        ];

        yield 'admin' => [array_merge($start('admin'), $formSteps, $currentSteps, $optionSteps, $richtextSteps)];
        yield 'editor' => [array_merge($start('editor'), $formSteps, $currentSteps, $optionSteps, $richtextSteps)];
        yield 'editor with TSconfig' => [
            array_merge($start('editor'), [
                $edit('edit%5Btt_content%5D%5B1%5D=edit&columnsOnly%5Btt_content%5D%5B0%5D=header_link'),
                $wizard(['P' => $parameters]),
                $treeConfiguration(),
                $tree('dataUrl'),
                $tree('filterUrl', '&q=Sub'),
                $tab('page', '&expandPage=4'),
                $tab('page', '&expandPage=3'),
                $tab('content', '&expandPage=4'),
                $tab('content', '&expandPage=3'),
                $tab('file', $uploads),
                $tab('file', $uploads . '&viewMode=tiles'),
                $tab('folder', $uploads),
            ]),
            ['editor' => implode("\n", [
                'options.pageTree.altElementBrowserMountPoints = 4',
                'options.defaultResourcesViewMode = list',
                'options.noThumbsInEB = 1',
                'options.folderTree.uploadFieldsInLinkBrowser = 0',
                'options.file_list.displayColumnSelector = 0',
            ])],
        ];
        yield 'editor with appended mounts' => [
            array_merge($start('editor'), [
                $edit('edit%5Btt_content%5D%5B1%5D=edit&columnsOnly%5Btt_content%5D%5B0%5D=header_link'),
                $wizard(['P' => $parameters, 'act' => 'page', 'expandPage' => '6']),
                $wizard(['P' => $parameters, 'act' => 'page', 'expandPage' => '8']),
                $wizard(['P' => $parameters, 'act' => 'page', 'expandPage' => '3']),
                $treeConfiguration(),
                $tree('dataUrl'),
            ]),
            ['editor' => "options.pageTree.altElementBrowserMountPoints = 8,3\noptions.pageTree.altElementBrowserMountPoints.append = 1"],
        ];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/LinkBrowserFixtures/links.csv');
        $this->writeSiteConfiguration(
            'links',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            ],
        );
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        GeneralUtility::rmdir($this->instancePath . '/typo3temp/assets/_processed_', true);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin');
        foreach (self::FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, self::content($content));
        }
        $paths = [];
        $iterator = new \RecursiveIteratorIterator(
            new \RecursiveDirectoryIterator($this->instancePath . '/fileadmin', \FilesystemIterator::SKIP_DOTS),
            \RecursiveIteratorIterator::CHILD_FIRST
        );
        foreach ($iterator as $path) {
            $paths[] = $path->getPathname();
        }
        $paths[] = $this->instancePath . '/fileadmin';
        foreach ($paths as $path) {
            touch($path, self::MTIME);
        }
        clearstatcache();
        $storage = $this->get(StorageRepository::class)->findByUid(1);
        foreach (array_keys(self::FILES) as $file) {
            $storage->getFile(substr($file, strlen('fileadmin')));
        }
    }

    private static function content(string $content): string
    {
        if (str_starts_with($content, '@')) {
            return (string)file_get_contents(ORIGINAL_ROOT . substr($content, 1));
        }
        return $content;
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $tsConfig = []): void
    {
        $this->scenarioStart = time();
        self::$languageDomainCacheBust = $this->get(PackageDependentCacheIdentifier::class)
            ->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString();
        $this->get(CacheManager::class)->getCache('ratelimiter')->flush();
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword(self::PASSWORD);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $connection->update('be_users', ['password' => $hash], ['deleted' => 0]);
        foreach ($tsConfig as $username => $typoScript) {
            $connection->update('be_users', ['TSconfig' => $typoScript], ['username' => $username]);
        }

        $database = $this->databaseContents();
        $files = $this->fileSystem();
        $jar = [];
        $recorded = [];
        $bodies = [];
        $locations = [];
        $previous = [];
        foreach ($steps as $step) {
            [$method, $url] = $step;
            $options = $step[2] ?? [];
            $template = [
                'url' => $url,
                'body' => $options['body'] ?? null,
            ];
            $body = $this->resolvePlaceholders($options['body'] ?? null, $bodies, $locations);
            $url = $this->resolvePlaceholders($url, $bodies, $locations);
            $request = [
                'method' => $method,
                'url' => $url,
                'headers' => $options['headers'] ?? [],
                'server' => [],
                'cookies' => $jar,
                'body' => $body,
                'template' => $template,
                'compare' => $options['compare'] ?? true,
            ];
            $response = $this->executeRequest($request);
            $jar = $this->updateJar($jar, $response['headers']['Set-Cookie'] ?? []);
            $location = implode("\n", $response['headers']['location'] ?? []);
            $bodies[] = $response['body'] . "\n" . $location;
            if ($location !== '') {
                $locations[] = $location;
            }
            $step = ['request' => $request, 'response' => $response];
            $step['response']['body'] = array_map(
                static fn(string $part): int => self::$parts[$part] ??= count(self::$parts),
                preg_split('/(?<=\n)|(nonce="[^"]*")/', $response['body'], -1, PREG_SPLIT_DELIM_CAPTURE | PREG_SPLIT_NO_EMPTY)
            );
            foreach (['database' => $this->observedTables(), 'files' => $this->fileSystem()] as $name => $state) {
                if ($state !== ($previous[$name] ?? null)) {
                    $step[$name] = $previous[$name] = $state;
                }
            }
            $recorded[] = $step;
        }

        self::$scenarios[$this->dataName()] = [
            'tsConfig' => $tsConfig,
            'database' => $database,
            'files' => $files,
            'steps' => $recorded,
        ];
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'parts' => array_map(strval(...), array_keys(self::$parts)), 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/link-browser.json', $json . "\n");
    }

    /**
     * Resolves the placeholders of a request template, in values and keys.
     */
    private function resolvePlaceholders(mixed $value, array $bodies, array $locations): mixed
    {
        if (is_array($value)) {
            $resolved = [];
            foreach ($value as $key => $item) {
                $key = is_string($key) ? $this->resolvePlaceholders($key, $bodies, $locations) : $key;
                $resolved[$key] = $this->resolvePlaceholders($item, $bodies, $locations);
            }
            return $resolved;
        }
        if (!is_string($value)) {
            return $value;
        }
        $value = str_replace('{languageDomainCacheBust}', self::$languageDomainCacheBust, $value);
        return preg_replace_callback('/\\{(requestToken|token:[^}]+|location|formAction|popViewId|linkPopup:[^}]+|rteLink|tab:[a-z]+|dataUrl|filterUrl)\\}/', static function (array $placeholder) use ($bodies, $locations): string {
            $name = $placeholder[1];
            if ($name === 'location') {
                return (string)end($locations);
            }
            $transform = static fn(string $value): string => $value;
            if ($name === 'requestToken') {
                $pattern = '/(?:name="__RequestToken" value="|"requestToken":")([^"]*)"/';
            } elseif ($name === 'formAction') {
                // the edit form, not the search form of an element browser opened since
                $pattern = '/<form\s+action="([^"]*\/record\/edit[^"]*)"\s+method="post"/';
                $transform = static fn(string $value): string => htmlspecialchars_decode($value);
            } elseif ($name === 'popViewId') {
                $pattern = '/name="popViewId" value="([^"]*)"/';
            } elseif (str_starts_with($name, 'linkPopup:')) {
                $pattern = '/href="([^"]*)" data-item-name="' . preg_quote(substr($name, 10), '/') . '"/';
                $transform = static fn(string $value): string => htmlspecialchars_decode($value);
            } elseif ($name === 'rteLink') {
                $pattern = '/&quot;routeUrl&quot;:&quot;(.*?)&quot;/';
                $transform = static fn(string $value): string => (string)json_decode('"' . htmlspecialchars_decode($value) . '"');
            } elseif ($name === 'dataUrl' || $name === 'filterUrl') {
                $pattern = '/"' . $name . '":"([^"]*)"/';
                $transform = static fn(string $value): string => (string)json_decode('"' . $value . '"');
            } elseif (str_starts_with($name, 'tab:')) {
                $pattern = '/<a href="([^"]*act=' . substr($name, 4) . '&amp;[^"]*)"\s+class="nav-link/';
                $transform = static fn(string $value): string => htmlspecialchars_decode($value);
            } else {
                $pattern = '#' . str_replace('/', '\\\\?/', preg_quote(substr($name, 6), '#')) . '\\?token=([0-9a-f]+)#';
            }
            foreach (array_reverse($bodies) as $body) {
                if (preg_match($pattern, $body, $matches)) {
                    return $transform($matches[1]);
                }
            }
            return '';
        }, $value);
    }

    /**
     * Runs one request through the entry point of `index.php` with a fresh container.
     */
    private function executeRequest(array $request): array
    {
        $uri = new \TYPO3\CMS\Core\Http\Uri($request['url']);
        $query = [];
        parse_str($uri->getQuery(), $query);
        $server = self::serverParams($request);
        FrameworkState::push();
        FrameworkState::reset();
        unset($GLOBALS['LANG'], $GLOBALS['BE_USER']);
        $GLOBALS['_SERVER'] = $server + $GLOBALS['_SERVER'];
        try {
            $container = Bootstrap::init(ClassLoadingInformation::getClassLoader());
            $time = time();
            $GLOBALS['EXEC_TIME'] = $time;
            $GLOBALS['SIM_EXEC_TIME'] = $time;
            $GLOBALS['ACCESS_TIME'] = $time - $time % 60;
            $GLOBALS['SIM_ACCESS_TIME'] = $GLOBALS['ACCESS_TIME'];
            $requestId = $container->get(RequestId::class);
            $globals = [
                'execTime' => $time,
                'requestId' => [
                    'long' => $requestId->long,
                    'short' => $requestId->short,
                    'microtime' => $requestId->microtime,
                    'nonce' => $requestId->nonce->value,
                ],
            ];
            $serverRequest = (new ServerRequest($uri, $request['method'], 'php://input', $request['headers'], $server))
                ->withCookieParams($request['cookies'])
                ->withQueryParams($query)
                ->withAttribute('typo3.testing.context', new InternalRequestContext());
            if ($request['body'] !== null) {
                $serverRequest = $serverRequest->withParsedBody($request['body']);
            }
            try {
                $response = $container->get(Application::class)->handle($serverRequest);
            } catch (StatusException $exception) {
                $response = $this->productionExceptionHandlerOutput($exception);
            } catch (\Throwable $exception) {
                $response = [
                    'status' => 500,
                    'headers' => [],
                    'body' => '',
                    'exception' => ['class' => get_class($exception), 'code' => $exception->getCode(), 'message' => $exception->getMessage()],
                ];
            }
            $globals['timeAfter'] = time();
        } finally {
            while (ob_get_level() > 1) {
                ob_end_clean();
            }
            FrameworkState::pop();
        }
        clearstatcache();
        if (is_array($response)) {
            return $response + ['globals' => $globals];
        }
        return [
            'status' => $response->getStatusCode(),
            'headers' => $response->getHeaders(),
            'body' => (string)$response->getBody(),
            'globals' => $globals,
        ];
    }

    /**
     * The server parameters a web server sets for the request (`$_SERVER`).
     */
    private static function serverParams(array $request): array
    {
        $uri = new \TYPO3\CMS\Core\Http\Uri($request['url']);
        $https = $uri->getScheme() === 'https';
        $host = $uri->getHost() . ($uri->getPort() !== null ? ':' . $uri->getPort() : '');
        $server = [
            'DOCUMENT_ROOT' => Environment::getPublicPath(),
            'HTTP_HOST' => $host,
            'SERVER_NAME' => $uri->getHost(),
            'SERVER_PORT' => (string)($uri->getPort() ?? ($https ? 443 : 80)),
            'SERVER_ADDR' => '127.0.0.1',
            'REMOTE_ADDR' => '127.0.0.1',
            'SCRIPT_NAME' => '/index.php',
            'SCRIPT_FILENAME' => Environment::getPublicPath() . '/index.php',
            'PHP_SELF' => '/index.php',
            'QUERY_STRING' => $uri->getQuery(),
            'REQUEST_URI' => $uri->getPath() . ($uri->getQuery() !== '' ? '?' . $uri->getQuery() : ''),
            'REQUEST_METHOD' => $request['method'],
            'HTTPS' => $https ? 'on' : 'off',
        ];
        foreach ($request['headers'] as $name => $value) {
            $server['HTTP_' . strtoupper(str_replace('-', '_', $name))] = $value;
        }
        return $request['server'] + $server;
    }

    private function productionExceptionHandlerOutput(StatusException $exception): array
    {
        $status = 500;
        foreach ($exception->getStatusHeaders() as $header) {
            if (preg_match('/^HTTP\/[\d.]+\s+(\d{3})/', $header, $matches)) {
                $status = (int)$matches[1];
                break;
            }
        }
        return [
            'status' => $status,
            'headers' => ['Content-Type' => ['text/html; charset=UTF-8']],
            'body' => GeneralUtility::makeInstance(ErrorPageController::class)->errorAction(
                $exception->getTitle(),
                $exception->getMessage(),
                $exception->getCode(),
                $status
            ),
            'exception' => ['class' => get_class($exception), 'code' => $exception->getCode()],
        ];
    }

    private function updateJar(array $jar, array $setCookies): array
    {
        foreach ($setCookies as $setCookie) {
            $parts = explode(';', $setCookie);
            [$name, $value] = explode('=', array_shift($parts), 2) + [1 => ''];
            $expired = $value === 'deleted';
            foreach ($parts as $part) {
                if (strcasecmp(trim($part), 'Max-Age=0') === 0) {
                    $expired = true;
                }
            }
            if ($expired) {
                unset($jar[$name]);
            } else {
                $jar[$name] = urldecode($value);
            }
        }
        return $jar;
    }

    /**
     * The observed tables; the file times FAL stores (`creation_date` is the inode change time,
     * `modification_date` of files written by a request the time of the request) are replaced
     * by markers.
     */
    private function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = [];
        foreach (self::OBSERVED_TABLES as $table => [$columns, $order]) {
            $rows = $connection
                ->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY ' . $order)
                ->fetchAllAssociative();
            if ($table === 'sys_file') {
                foreach ($rows as &$row) {
                    $row['creation_date'] = (int)$row['creation_date'] > 0 ? '@ctime' : $row['creation_date'];
                    $row['modification_date'] = (int)$row['modification_date'] >= $this->scenarioStart - 60 ? '@mtime' : $row['modification_date'];
                }
                unset($row);
            }
            $tables[$table] = $rows;
        }
        return $tables;
    }

    /**
     * The files and folders of `fileadmin/` and of the processing folder of the fallback storage:
     * type, size and SHA1 of the files, the modification time of both.
     */
    private function fileSystem(): array
    {
        clearstatcache();
        $entries = [];
        foreach (['fileadmin', 'typo3temp/assets/_processed_'] as $root) {
            $directory = $this->instancePath . '/' . $root;
            if (!is_dir($directory)) {
                continue;
            }
            $entries[$root] = ['type' => 'dir', 'mtime' => filemtime($directory)];
            $iterator = new \RecursiveIteratorIterator(
                new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS),
                \RecursiveIteratorIterator::SELF_FIRST
            );
            foreach ($iterator as $path) {
                $relative = $root . '/' . substr($path->getPathname(), strlen($directory) + 1);
                if ($path->isDir()) {
                    $entries[$relative] = ['type' => 'dir', 'mtime' => $path->getMTime()];
                } else {
                    $content = (string)file_get_contents($path->getPathname());
                    $entries[$relative] = [
                        'type' => 'file',
                        'mtime' => $path->getMTime(),
                        'size' => strlen($content),
                        'sha1' => sha1($content),
                    ];
                    if (strlen($content) <= 65536) {
                        $entries[$relative]['content'] = base64_encode($content);
                    }
                }
            }
        }
        ksort($entries, SORT_STRING);
        return $entries;
    }

    private function databaseContents(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $contents = [];
        foreach ($connection->createSchemaManager()->listTableNames() as $table) {
            if (str_starts_with($table, 'cache_')) {
                continue;
            }
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $rows = $queryBuilder->select('*')->from($table)->executeQuery()->fetchAllAssociative();
            if ($rows !== []) {
                $contents[$table] = $rows;
            }
        }
        return $contents;
    }

    /**
     * The merged `Configuration/Backend/Modules.php` of the active packages, as the
     * `backend.modules` service collects them.
     */
    public static function moduleConfigurations(PackageManager $packageManager): array
    {
        $modules = [];
        foreach ($packageManager->getActivePackages() as $package) {
            $file = $package->getPackagePath() . 'Configuration/Backend/Modules.php';
            if (!is_file($file)) {
                continue;
            }
            $definitions = require $file;
            if (!is_array($definitions)) {
                continue;
            }
            foreach ($definitions as &$definition) {
                $definition['packageName'] = $package->getValueFromComposerManifest('name');
                $definition['absolutePackagePath'] = $package->getPackagePath();
            }
            unset($definition);
            $modules = array_merge($modules, $definitions);
        }
        return json_decode(json_encode($modules, JSON_PARTIAL_OUTPUT_ON_ERROR), true);
    }

    /**
     * What the system information toolbar item reads of PHP and the database.
     */
    public static function systemInformation(): array
    {
        $debuggers = [];
        foreach (['xdebug', 'Zend Debugger'] as $debugger) {
            if (extension_loaded($debugger)) {
                $debuggers[] = sprintf('%s %s', $debugger, phpversion($debugger) ?: '');
            }
        }
        $databases = [];
        $connectionPool = GeneralUtility::makeInstance(ConnectionPool::class);
        foreach ($connectionPool->getConnectionNames() as $connectionName) {
            $databases[$connectionName] = $connectionPool->getConnectionByName($connectionName)->getPlatformServerVersion();
        }
        return [
            'phpVersion' => PHP_VERSION,
            'operatingSystem' => PHP_OS . ' ' . php_uname('r'),
            'operatingSystemFamily' => PHP_OS_FAMILY,
            'webServer' => $_SERVER['SERVER_SOFTWARE'] ?? '',
            'debuggers' => $debuggers,
            'databases' => $databases,
            'composerMode' => Environment::isComposerMode(),
            'timezone' => date_default_timezone_get(),
        ];
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $javaScriptModules = $package->getPackagePath() . 'Configuration/JavaScriptModules.php';
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'version' => $package->getPackageMetaData()->getVersion(),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
                'javaScriptModules' => is_file($javaScriptModules) ? require $javaScriptModules : null,
            ];
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $schema = $connection
            ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'cache_%' AND name NOT LIKE 'sqlite_%'")
            ->fetchFirstColumn();
        $routes = [];
        foreach ($this->get(Router::class)->getRoutes() as $identifier => $route) {
            $options = $route->getOptions();
            unset($options['compiler_class'], $options['utf8'], $options['absolutePackagePath']);
            if (($options['module'] ?? null) instanceof ModuleInterface) {
                $options['module'] = $options['module']->getIdentifier();
            }
            $routes[$identifier] = [
                'path' => $route->getPath(),
                'methods' => $route->getMethods(),
                'options' => json_decode(json_encode($options, JSON_PARTIAL_OUTPUT_ON_ERROR), true),
            ];
        }
        $resolver = $this->get(MiddlewareStackResolver::class);
        $importMap = $this->get(ImportMapFactory::class)->create();
        $importMaps = (new \ReflectionMethod($importMap, 'getImportMaps'))->invoke($importMap);
        $cacheIdentifier = $this->get(PackageDependentCacheIdentifier::class);
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'labelsPath' => Environment::getLabelsPath(),
            'context' => (string)Environment::getContext(),
            'packages' => $packages,
            'schema' => $schema,
            'middlewares' => [
                'core' => array_keys($resolver->resolve('core')->getArrayCopy()),
                'backend' => array_keys($resolver->resolve('backend')->getArrayCopy()),
                'frontend' => array_keys($resolver->resolve('frontend')->getArrayCopy()),
            ],
            'routes' => $routes,
            'modules' => self::moduleConfigurations($this->get(PackageManager::class)),
            'systemInformation' => self::systemInformation(),
            'sites' => ['links' => file_get_contents($this->instancePath . '/typo3conf/sites/links/config.yaml')],
            'mtime' => self::MTIME,
            'backendIconsCacheIdentifier' => $this->get(IconRegistry::class)->getBackendIconsCacheIdentifier(),
            'javaScriptLanguageDomainCacheIdentifier' => $cacheIdentifier->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString(),
            'importMaps' => $importMaps,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'BE' => $GLOBALS['TYPO3_CONF_VARS']['BE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
                'EXTENSIONS' => $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'] ?? [],
                'EXTCONF' => ['backend' => $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['backend'] ?? []],
                'LANG' => $GLOBALS['TYPO3_CONF_VARS']['LANG'] ?? [],
                'RTE' => $GLOBALS['TYPO3_CONF_VARS']['RTE'] ?? [],
            ],
            'codeEditor' => json_decode(json_encode((new \ReflectionMethod(CodeEditor::class, 'buildConfiguration'))->invoke(GeneralUtility::makeInstance(CodeEditor::class))), true),
            'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize(),
        ];
    }
}
