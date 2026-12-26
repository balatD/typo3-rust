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
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\FrameworkState;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequestContext;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/../../schema/oracle/StoredSchema.php';
require_once __DIR__ . '/../../schema/oracle/DataSetsOfTheSystem.php';

/**
 * Records editing records in the backend (`record_edit`, `EditDocumentController` with FormEngine):
 * the edit forms of pages and content elements, new records with default values, saving through
 * the DataHandler with "save", "save and close", "save and view", "save and new", closing and
 * deleting, for an administrator and an editor, through TYPO3's `Core\Http\Application`, together
 * with the database after each request.
 *
 * Placeholders of the request templates are resolved from the responses before: `{token:<path>}`
 * (route token of the latest link to the path), `{location}` (latest redirect), `{formAction}`
 * and `{popViewId}` (of the latest edit form), `{new:<table>}` (the NEW id of the latest form).
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/FormEngineOracleTest.php
 */
final class FormEngineOracleTest extends FunctionalTestCase
{
    use \TYPO3\CMS\RustOracle\Schema\DataSetsOfTheSystem;

    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
        'FR' => ['id' => 2, 'title' => 'Français', 'locale' => 'fr_FR.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'rte_ckeditor', 'filelist', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust FormEngine',
        ],
    ];

    private const PASSWORD = 'password';

    /**
     * Files of the instance the scenarios read (relative to the public path).
     */
    private const FILES = [];

    /**
     * Tables recorded after each request, with their order.
     */
    private const OBSERVED_TABLES = [
        'be_sessions' => 'ses_id',
        'sys_log' => 'uid',
        'be_users' => 'uid',
        'sys_registry' => 'uid',
        'sys_lockedrecords' => 'uid',
        'sys_history' => 'uid',
        'sys_refindex' => 'hash',
        'pages' => 'uid',
        'tt_content' => 'uid',
        'sys_category_record_mm' => 'uid_local,uid_foreign',
    ];

    private static array $environment = [];
    private static string $languageDomainCacheBust = '';
    private static array $scenarios = [];

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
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
        $layout = static fn(string $query): array => [
            'GET',
            $https . '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&' . $query,
            ['headers' => ['Referer' => $https . '/typo3/main'], 'compare' => false],
        ];
        $returnUrl = static fn(int $id): string => '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&id=' . $id;
        // What the edit links of the Page module point to
        $edit = static fn(string $query, int $returnTo = 1): array => [
            'GET',
            $https . '/typo3/record/edit?token={token:/typo3/record/edit}&' . $query
                . '&returnUrl=%2Ftypo3%2Fmodule%2Fweb%2Flayout%3Ftoken%3D{token:/typo3/module/web/layout}%26id%3D' . $returnTo,
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $follow = ['GET', $https . '{location}', ['headers' => ['Referer' => $https . '/typo3/main']]];
        // A submission of the latest form with its hidden fields and the fields given
        $submit = static fn(array $body, int $returnTo = 1): array => [
            'POST',
            $https . '{formAction}',
            ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => $body + [
                'returnUrl' => $returnUrl($returnTo),
                'popViewId' => '{popViewId}',
                'closeDoc' => '0',
                'returnNewPageId' => '0',
            ]],
        ];
        $start = static fn(string $username): array => [$loginPage, $login($username), $main, $layout('id=1')];
        // The contextual sidebar of the Page module (record_edit_contextual)
        $contextual = static fn(string $query): array => [
            'GET',
            $https . '/typo3/record/edit/contextual?token={token:/typo3/record/edit/contextual}&' . $query
                . '&module=web_layout&returnUrl=%2Ftypo3%2Fmodule%2Fweb%2Flayout%3Ftoken%3D{token:/typo3/module/web/layout}%26id%3D1',
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $submitContextual = static fn(array $body): array => [
            'POST',
            $https . '{formAction}',
            ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => $body + [
                'returnUrl' => $returnUrl(1),
                'closeDoc' => '0',
            ]],
        ];
        $module = static fn(string $path, string $query): array => [
            'GET',
            $https . '/typo3/module' . $path . '?token={token:/typo3/module' . $path . '}&' . $query,
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $ajax = static fn(string $path, string $query = ''): array => ['GET', $https . '/typo3/ajax' . $path . '?token={token:/typo3/ajax' . $path . '}' . ($query !== '' ? '&' . $query : '')];
        // What the tree element of a select or category field requests
        $tree = static fn(string $table, string $field, int $uid, string $recordType, string $command = 'edit', string $defaultValues = '[]'): array => $ajax('/record/tree/fetchData', http_build_query([
            'uid' => $uid,
            'command' => $command,
            'tableName' => $table,
            'fieldName' => $field,
            'defaultValues' => $defaultValues,
            'overrideValues' => '[]',
            'recordTypeValue' => $recordType,
            'flexFormSheetName' => '',
            'flexFormFieldName' => '',
            'flexFormContainerName' => '',
            'dataStructureIdentifier' => '',
            'flexFormContainerFieldName' => '',
            'flexFormContainerIdentifier' => '',
            'flexFormSectionContainerIsNew' => '',
        ]));
        $newHeader = 'edit%5Btt_content%5D%5B1%5D=new&defVals%5Btt_content%5D%5BcolPos%5D=0&defVals%5Btt_content%5D%5BCType%5D=header&defVals%5Btt_content%5D%5Bsys_language_uid%5D=0';

        yield 'admin' => [array_merge($start('admin'), [
            $edit('edit%5Bpages%5D%5B1%5D=edit'),
            $submit(['data' => ['pages' => ['1' => ['title' => 'Home & more', 'nav_title' => 'Start', 'hidden' => '0']]], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            $edit('edit%5Btt_content%5D%5B3%5D=edit'),
            $submit(['data' => ['tt_content' => ['3' => ['header' => 'Just a header, saved', 'header_layout' => '3', 'subheader' => 'Sub']]], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            $submit(['data' => ['tt_content' => ['3' => ['header' => 'Saved and closed']]], '_saveandclosedok' => '1', 'doSave' => '1']),
            $edit('edit%5Btt_content%5D%5B4%5D=edit'),
            $submit(['data' => ['tt_content' => ['4' => ['bodytext' => "One\nTwo", 'bullets_type' => '1']]], '_savedokview' => '1', 'doSave' => '1']),
            $follow,
            $edit($newHeader),
            $submit(['data' => ['tt_content' => ['{new:tt_content}' => ['header' => 'Created', 'CType' => 'header', 'colPos' => '0', 'sys_language_uid' => '0', 'pid' => '1']]], '_savedoknew' => '1', 'doSave' => '1']),
            $follow,
            $submit(['closeDoc' => '1']),
            $edit('edit%5Btt_content%5D%5B7%5D=edit'),
            $edit('edit%5Btt_content%5D%5B8%5D=edit'),
            $edit('edit%5Btt_content%5D%5B9%5D=edit'),
            $edit('edit%5Btt_content%5D%5B6%5D=edit'),
            $submit(['cmd' => ['tt_content' => ['6' => ['delete' => '1']]], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            $edit('edit%5Btt_content%5D%5B10%5D=edit'),
            $edit('edit%5Btt_content%5D%5B42%5D=edit', 4),
            $edit('edit%5Btt_content%5D%5B53%5D=edit', 5),
            $edit('edit%5Bpages%5D%5B4%5D=edit', 4),
            $edit('edit%5Bpages%5D%5B6%5D=edit', 6),
            $edit('edit%5Bpages%5D%5B7%5D=edit', 7),
            $edit('edit%5Btt_content%5D%5B999%5D=edit'),
            $edit('edit%5Btt_content%5D%5B3,5%5D=edit'),
            $edit('edit%5Btt_content%5D%5B3%5D=edit&columnsOnly%5Btt_content%5D=header,header_layout'),
            $edit('edit%5Bpages%5D%5B1%5D=new'),
            $submit(['data' => ['pages' => ['{new:pages}' => ['title' => 'A new page', 'pid' => '1']]], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            $edit('edit%5Btt_content%5D%5B3%5D=edit&module=web_layout'),
            $contextual('edit%5Btt_content%5D%5B3%5D=edit'),
            $submitContextual(['data' => ['tt_content' => ['3' => ['header' => 'Saved in the sidebar']]], '_savedok' => '1']),
            $follow,
            $submitContextual(['data' => ['tt_content' => ['3' => ['header' => 'Saved and closed in the sidebar']]], '_saveandclosedok' => '1']),
            $follow,
            $contextual('edit%5Bpages%5D%5B1%5D=edit'),
            $submitContextual(['closeDoc' => '1']),
            $follow,
            $edit('edit%5Btt_content%5D%5B1%5D=edit'),
            $submit(['data' => ['tt_content' => ['1' => ['bodytext' => '<p>Hello <b>rich</b> text &amp; <a href="t3://page?uid=2">a link</a></p><ul><li>One</li></ul>']]], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            $edit('edit%5Btt_content%5D%5B2%5D=edit'),
        ])];
        yield 'editor' => [array_merge($start('editor'), [
            $edit('edit%5Bpages%5D%5B1%5D=edit'),
            $submit(['data' => ['pages' => ['1' => ['title' => 'Edited by the editor', 'hidden' => '0']]], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            $edit('edit%5Btt_content%5D%5B3%5D=edit'),
            $submit(['data' => ['tt_content' => ['3' => ['header' => 'Editor header', 'hidden' => '1']]], '_saveandclosedok' => '1', 'doSave' => '1']),
            $edit('edit%5Btt_content%5D%5B7%5D=edit'),
            $edit($newHeader),
            $submit(['data' => ['tt_content' => ['{new:tt_content}' => ['header' => 'Created by the editor', 'CType' => 'header', 'colPos' => '0', 'sys_language_uid' => '0', 'pid' => '1']]], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            $edit('edit%5Btt_content%5D%5B53%5D=edit', 5),
            $edit('edit%5Bpages%5D%5B4%5D=edit', 4),
            $edit('edit%5Btt_content%5D%5B1%5D=edit'),
            $submit(['data' => ['tt_content' => ['1' => ['bodytext' => "<p>Edited\n<i>by</i> the editor</p>"]]], '_saveandclosedok' => '1', 'doSave' => '1']),
        ])];
        // Records other users edit: by a backend user, by a user known only by name, and an expired lock
        $now = time();
        yield 'locked' => [array_merge($start('editor'), [
            $module('/web/layout', 'id=1'),
            $module('/content/records', 'id=1'),
            $ajax('/page/tree/fetchData'),
            $edit('edit%5Btt_content%5D%5B3%5D=edit'),
            $contextual('edit%5Btt_content%5D%5B3%5D=edit'),
            $edit('edit%5Bpages%5D%5B2%5D=edit'),
            $edit('edit%5Btt_content%5D%5B4%5D=edit'),
        ]), [], ['sys_lockedrecords' => [
            ['userid' => 1, 'feuserid' => 0, 'username' => 'admin', 'tstamp' => $now - 300, 'record_table' => 'tt_content', 'record_uid' => 3, 'record_pid' => 1],
            ['userid' => 0, 'feuserid' => 0, 'username' => 'someone', 'tstamp' => $now - 4000, 'record_table' => 'pages', 'record_uid' => 2, 'record_pid' => 0],
            ['userid' => 1, 'feuserid' => 0, 'username' => 'admin', 'tstamp' => $now - 7300, 'record_table' => 'tt_content', 'record_uid' => 4, 'record_pid' => 1],
        ]]];
        $localize = static fn(array $body): array => [
            'POST',
            $https . '/typo3/ajax/wizard/localization/localize?token={token:/typo3/ajax/wizard/localization/localize}',
            ['body' => $body],
        ];
        // Translated records show the values of their default language record next to the fields
        yield 'translated' => [array_merge($start('admin'), [
            $edit('edit%5Btt_content%5D%5B43%5D=edit', 4),
            $submit(['data' => ['tt_content' => ['43' => ['header' => 'Erstes, gespeichert', 'bodytext' => 'Neuer Text']]], '_savedok' => '1', 'doSave' => '1'], 4),
            $follow,
            $edit('edit%5Btt_content%5D%5B44%5D=edit&module=web_layout', 4),
            $contextual('edit%5Btt_content%5D%5B44%5D=edit'),
            $edit('edit%5Bpages%5D%5B15%5D=edit', 4),
            $edit('edit%5Bpages%5D%5B17%5D=edit'),
            $submit(['data' => ['pages' => ['17' => ['title' => 'Startseite, gespeichert', 'nav_title' => 'Start']]], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            // A new translation of a content element, then its form
            $localize(['recordType' => 'pages', 'recordUid' => '4', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '2', 'localizationMode' => 'localize', 'localizationHandler' => 'manual', 'selectedRecordUids' => ['41']]]),
            $edit('edit%5Btt_content%5D%5B102%5D=edit', 4),
            $submit(['data' => ['tt_content' => ['102' => ['header' => 'Deuxième']]], '_saveandclosedok' => '1', 'doSave' => '1'], 4),
        ])];
        yield 'translated editor' => [array_merge($start('editor'), [
            $edit('edit%5Btt_content%5D%5B43%5D=edit', 4),
            $submit(['data' => ['tt_content' => ['43' => ['hidden' => '1']]], '_savedok' => '1', 'doSave' => '1'], 4),
            $follow,
            $edit('edit%5Bpages%5D%5B15%5D=edit', 4),
        ])];
        yield 'trees' => [array_merge($start('admin'), [
            $edit('edit%5Bpages%5D%5B1%5D=edit'),
            $tree('pages', 'categories', 1, '1'),
            $tree('tt_content', 'categories', 1, 'text'),
            $tree('tt_content', 'categories', 1, 'header', 'new', '{"tt_content":{"colPos":"0","CType":"header"}}'),
            $tree('sys_category', 'parent', 1, '0'),
            $tree('be_users', 'category_perms', 2, '0'),
            $tree('tt_content_missing', 'categories', 1, 'text'),
            $tree('tt_content', 'missing', 1, 'text'),
            // The code completion of the code editor's TypoScript mode
            $ajax('/code-editor/tsref'),
            $ajax('/code-editor/codecompletion/load-templates', 'pageId=2'),
            $ajax('/code-editor/codecompletion/load-templates', 'pageId=0'),
        ]), [], ['sys_template' => [
            ['pid' => 2, 'title' => 'Sub', 'root' => 0, 'clear' => 0, 'sorting' => 256, 'config' => implode("\n", [
                'page = PAGE',
                'page.10 = TEXT',
                'page.10.value = A value that is longer than twenty characters',
                'page.20 = COA',
                'page.20.0 = TEXT',
                'page.20.0.value = {$sub.text}',
                'lib.empty =',
                'temp.zero = 0',
                '[page["uid"] == 99]',
                'page.30 = TEXT',
                '[END]',
            ])],
        ], 'sys_category_record_mm' => [
            ['uid_local' => 2, 'uid_foreign' => 1, 'tablenames' => 'pages', 'fieldname' => 'categories', 'sorting' => 0, 'sorting_foreign' => 1],
            ['uid_local' => 7, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'categories', 'sorting' => 0, 'sorting_foreign' => 1],
            ['uid_local' => 3, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'categories', 'sorting' => 0, 'sorting_foreign' => 2],
        ]]];
        // A user with category mounts, and starting points that are not all within them
        yield 'tree mounts' => [array_merge($start('categorist'), [
            $tree('pages', 'categories', 1, '1'),
            $tree('tt_content', 'categories', 1, 'text'),
            $ajax('/code-editor/codecompletion/load-templates', 'pageId=1'),
        ]), ['categorist' => 'page.TCEFORM.tt_content.categories.config.treeConfig.startingPoints = 1,4'], ['be_users' => [
            ['uid' => 3, 'pid' => 0, 'username' => 'categorist', 'admin' => 0, 'usergroup' => '1', 'realName' => 'Categorist', 'lang' => 'default', 'options' => 3, 'category_perms' => '2,4'],
        ]]];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/ModulesFixtures/modules.csv');
        $this->writeSiteConfiguration(
            'modules',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
                $this->buildLanguageConfiguration('FR', '/fr/', ['EN']),
            ],
        );
        $this->setUpFrontendRootPage(1, [], ['title' => 'Modules']);
        // A storage of its own: StorageRepository would otherwise create one and probe the case
        // sensitivity of the file system
        $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_storage')->insert('sys_file_storage', [
            'uid' => 1,
            'pid' => 0,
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
        ]);
        foreach (self::FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, $content);
        }
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $tsConfig = [], array $records = []): void
    {
        self::$languageDomainCacheBust = $this->get(PackageDependentCacheIdentifier::class)
            ->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString();
        $this->get(CacheManager::class)->getCache('ratelimiter')->flush();
        foreach ($records as $table => $rows) {
            foreach ($rows as $row) {
                $this->get(ConnectionPool::class)->getConnectionForTable($table)->insert($table, $row);
            }
        }
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword(self::PASSWORD);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $connection->update('be_users', ['password' => $hash], ['deleted' => 0]);
        foreach ($tsConfig as $username => $typoScript) {
            $connection->update('be_users', ['TSconfig' => $typoScript], ['username' => $username]);
        }

        $database = $this->databaseContents();
        $jar = [];
        $recorded = [];
        $bodies = [];
        $locations = [];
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
            $recorded[] = [
                'request' => $request,
                'response' => $response,
                'database' => $this->observedTables(),
            ];
        }

        self::$scenarios[$this->dataName()] = [
            'tsConfig' => $tsConfig,
            'database' => $database,
            'steps' => $recorded,
        ];
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/form-engine.json', $json . "\n");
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
        return preg_replace_callback('/\\{(requestToken|token:[^}]+|location|formAction|popViewId|new:[a-z_]+)\\}/', static function (array $placeholder) use ($bodies, $locations): string {
            $name = $placeholder[1];
            if ($name === 'location') {
                return (string)end($locations);
            }
            $decode = false;
            if ($name === 'requestToken') {
                $pattern = '/(?:name="__RequestToken" value="|"requestToken":")([^"]*)"/';
            } elseif ($name === 'formAction') {
                $pattern = '/<form\s+action="([^"]*)"\s+method="post"/';
                $decode = true;
            } elseif ($name === 'popViewId') {
                $pattern = '/name="popViewId" value="([^"]*)"/';
            } elseif (str_starts_with($name, 'new:')) {
                $pattern = '/data\[' . preg_quote(substr($name, 4), '/') . '\]\[(NEW[0-9a-zA-Z]+)\]/';
            } else {
                $pattern = '#' . str_replace('/', '\\\\?/', preg_quote(substr($name, 6), '#')) . '\\?token=([0-9a-f]+)#';
            }
            foreach (array_reverse($bodies) as $body) {
                if (preg_match($pattern, $body, $matches)) {
                    return $decode ? htmlspecialchars_decode($matches[1]) : $matches[1];
                }
            }
            return '';
        }, $value);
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

    private function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = [];
        foreach (self::OBSERVED_TABLES as $table => $order) {
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $columns = $table === 'be_users' ? ['uid', 'username', 'lastlogin', 'uc', 'user_settings'] : ['*'];
            $queryBuilder->select(...$columns)->from($table);
            foreach (explode(',', $order) as $column) {
                $queryBuilder->addOrderBy($column);
            }
            $tables[$table] = $queryBuilder->executeQuery()->fetchAllAssociative();
        }
        return $tables;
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
        $schema = \TYPO3\CMS\RustOracle\Schema\StoredSchema::statements($connection);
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
            'sites' => ['modules' => file_get_contents($this->instancePath . '/typo3conf/sites/modules/config.yaml')],
            'files' => self::FILES,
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
