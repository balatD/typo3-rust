<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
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

/**
 * Records the requests that change data in the backend, as the backend JavaScript sends them:
 * `tce_db` with redirect and `record_process` (`SimpleDataHandlerController`), the visibility
 * toggle of the Page and List module, the page tree's drag & drop and page creation, the
 * clipboard, for an administrator and an editor (page permissions, table and field access,
 * content types), through TYPO3's `Core\Http\Application`, with `sys_log`, `sys_history`,
 * `sys_refindex` and the touched tables after every request.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendActionsOracleTest.php
 */
final class BackendActionsOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
        'FR' => ['id' => 2, 'title' => 'Français', 'locale' => 'fr_FR.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'filelist', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Actions',
        ],
    ];

    private const PASSWORD = 'password';

    /**
     * The tables written after every request, with the columns and order they are compared in.
     */
    private const OBSERVED_TABLES = [
        'be_sessions' => ['*', 'ses_id'],
        'be_users' => ['uid, username, lastlogin, uc, user_settings', 'uid'],
        'sys_log' => ['*', 'uid'],
        'sys_history' => ['*', 'uid'],
        'sys_refindex' => ['*', 'hash'],
        'pages' => ['*', 'uid'],
        'tt_content' => ['*', 'uid'],
        'sys_category' => ['*', 'uid'],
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
        $query = static fn(array $parameters): string => http_build_query($parameters, '', '&', PHP_QUERY_RFC3986);
        $ajax = static fn(string $path, string $query = '', string $method = 'GET', array $body = []): array => [
            $method,
            $https . '/typo3/ajax' . $path . '?token={token:/typo3/ajax' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            $body !== [] ? ['body' => $body] : [],
        ];
        $module = static fn(string $path, string $query = ''): array => [
            'GET',
            $https . '/typo3/module' . $path . '?token={token:/typo3/module' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $layout = static fn(string $query): array => $module('/web/layout', $query);
        $records = static fn(string $query): array => $module('/content/records', $query);
        // the return URL of the content frame, as `ContextMenuActions.getReturnUrl()` encodes it
        $returnUrl = static fn(string $path, string $query): string => rawurlencode('/typo3/module' . $path . '?token=')
            . '{token:/typo3/module' . $path . '}' . rawurlencode('&' . $query);
        $commit = static fn(array $parameters, string $redirect = ''): array => [
            'GET',
            $https . '/typo3/record/commit?token={token:/typo3/record/commit}&' . $query($parameters) . ($redirect !== '' ? '&redirect=' . $redirect : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        // `AjaxDataHandler.process()` sends the parameters as query string of a GET request
        $process = static fn(array $parameters): array => $ajax('/record/process', $query($parameters));
        // the page tree posts its commands form encoded
        $tree = static fn(array $body): array => $ajax('/record/process', '', 'POST', $body);
        $toggle = static fn(string $table, string $uid, string $action): array => $ajax('/record/toggle-visibility', '', 'POST', ['table' => $table, 'uid' => $uid, 'action' => $action]);
        $start = static fn(string $username): array => [$loginPage, $login($username), $main];
        $contextMenu = static fn(string $query): array => $ajax('/context-menu', $query);
        // the modal of `NewContentElementWizardButton` loads the wizard
        $wizard = static fn(string $query): array => [
            'GET',
            $https . '/typo3/record/content/wizard/new?token={token:/typo3/record/content/wizard/new}&' . $query,
            [],
        ];
        // the wizard opened without a column posts the selected type to its position map
        $positionMap = static fn(string $query, array $body): array => [
            'POST',
            $https . '/typo3/record/content/wizard/new?token={token:/typo3/record/content/wizard/new}&action=positionMap&' . $query,
            ['body' => $body],
        ];
        // the steps of the localization wizard
        $localization = static fn(string $path, string $query): array => $ajax('/wizard/localization/' . $path, $query);
        $localize = static fn(array $body): array => $ajax('/wizard/localization/localize', '', 'POST', $body);
        $moveElement = static fn(string $query): array => [
            'GET',
            $https . '/typo3/record/move?token={token:/typo3/record/move}&' . $query,
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $movePage = static fn(string $query): array => [
            'GET',
            $https . '/typo3/page/move?token={token:/typo3/page/move}&' . $query,
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $newRecord = static fn(string $query): array => [
            'GET',
            $https . '/typo3/record/new?token={token:/typo3/record/new}&' . $query,
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        // `ContextMenuActions.copy()`, `.cut()` and `.clipboardRelease()`
        $contextMenuClipboard = static fn(string $table, int $uid, ?bool $copy): array => $ajax(
            '/context-menu/clipboard',
            'CB%5Bel%5D%5B' . $table . '%7C' . $uid . '%5D=' . ($copy === null ? '0' : '1') . ($copy === null ? '' : '&CB%5BsetCopyMode%5D=' . ($copy ? '1' : '0'))
        );
        $clipboardPanel = static fn(array $body, string $action = ''): array => [
            'POST',
            $https . '/typo3/clipboard/process?token={token:/typo3/clipboard/process}' . ($action !== '' ? '&action=' . $action : ''),
            ['body' => $body],
        ];
        // the form of the List module, submitted by its multi record selection actions
        $listForm = static fn(string $query, array $body): array => [
            'POST',
            $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&' . $query,
            ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => $body],
        ];

        $admin = [
            $toggle('tt_content', '1', 'hide'),
            $toggle('tt_content', '1', 'show'),
            $toggle('pages', '4', 'hide'),
            $toggle('pages', '4', 'show'),
            $toggle('tt_content', '50', 'show'),
            $ajax('/record/toggle-visibility', '', 'POST', ['table' => 'tt_content', 'uid' => '1']),
            $toggle('tt_content', '1', 'toggle'),
            $toggle('tx_unknown', '1', 'hide'),
            $toggle('sys_file', '1', 'hide'),
            $toggle('tt_content', '999', 'hide'),
            $commit(['data' => ['tt_content' => [2 => ['hidden' => 1]]]], $returnUrl('/web/layout', 'id=1')),
            $layout('id=1'),
            $commit(['data' => ['pages' => [5 => ['nav_hide' => 1]]]], $returnUrl('/web/layout', 'id=5')),
            $layout('id=5'),
            $layout('id=5'),
            $commit(['data' => ['tt_content' => [3 => ['header' => 'No redirect']]]]),
            $commit(['data' => ['tt_content' => [3 => ['hidden' => 1]]]], rawurlencode('https://example.com/evil')),
            $process(['cmd' => ['tt_content' => [3 => ['delete' => 1]]]]),
            $process(['cmd' => ['tt_content' => [4 => ['move' => ['action' => 'paste', 'target' => -1, 'update' => ['colPos' => 0, 'sys_language_uid' => 0]]]]]]),
            $process(['cmd' => ['tt_content' => [5 => ['copy' => ['action' => 'paste', 'target' => 3, 'update' => ['colPos' => 1, 'sys_language_uid' => 0]]]]]]),
            $process(['cmd' => ['tt_content' => [7 => ['copy' => ['action' => 'paste', 'target' => 3, 'update' => ['colPos' => 2, 'sys_language_uid' => 0]]]]]]),
            $process(['data' => ['pages' => [4 => ['title' => 'Renamed & translated']]]]),
            $process(['cmd' => ['tt_content' => [999 => ['delete' => 1]]]]),
            $tree(['data' => ['pages' => ['NEW5f2a1b' => ['pid' => '1', 'title' => 'Tree page', 'doktype' => '1']]]]),
            $tree(['data' => ['pages' => ['NEW7c3d4e' => ['pid' => '-5', 'title' => 'After hidden content', 'doktype' => '254']]]]),
            $tree(['cmd' => ['pages' => [13 => ['move' => '6']]]]),
            $tree(['cmd' => ['pages' => [8 => ['copy' => '-9']]]]),
            $tree(['cmd' => ['pages' => [12 => ['delete' => '1']]]]),
            $tree(['data' => ['pages' => [7 => ['title' => 'Shortcut renamed']]]]),
            $layout('id=1'),
            $layout('id=3'),
            $contextMenuClipboard('tt_content', 1, true),
            $contextMenu('table=tt_content&uid=2'),
            $contextMenu('table=tt_content&uid=1'),
            $layout('id=1'),
            $commit(['CB' => ['paste' => 'tt_content|-2', 'pad' => 'normal']], $returnUrl('/web/layout', 'id=1')),
            $layout('id=1'),
            $contextMenuClipboard('tt_content', 41, false),
            $process(['CB' => ['paste' => 'tt_content|1', 'pad' => 'normal', 'update' => ['colPos' => 0, 'sys_language_uid' => 0]]]),
            $contextMenuClipboard('pages', 13, true),
            $contextMenu('table=pages&uid=6'),
            $contextMenu('table=pages&uid=13'),
            $commit(['CB' => ['paste' => 'pages|6', 'pad' => 'normal']], $returnUrl('/content/records', 'id=6')),
            $records('id=6'),
            $clipboardPanel(['table' => ''], 'getClipboardData'),
            $clipboardPanel(['CB' => ['setP' => 'tab_1']]),
            $listForm('id=6', ['cmd' => 'copyMarked', 'cmd_table' => 'sys_category', 'CBC' => ['sys_category|1' => '1', 'sys_category|2' => '1', 'tt_content|60' => '1']]),
            $clipboardPanel(['table' => 'sys_category'], 'getClipboardData'),
            $listForm('id=6', ['cmd' => 'removeMarked', 'cmd_table' => 'sys_category', 'CBC' => ['sys_category|1' => '1']]),
            $records('id=6&table=sys_category'),
            $clipboardPanel(['CB' => ['removeAll' => 'tab_1', 'setP' => 'normal']]),
            $listForm('id=6&table=sys_category', ['cmd' => 'delete', 'cmd_table' => 'sys_category', 'CBC' => ['sys_category|3' => '1', 'sys_category|4' => '0', 'tt_content|60' => '1']]),
            $clipboardPanel(['CB' => ['remove' => 'pages|13']], 'getClipboardData'),
            $contextMenuClipboard('sys_category', 5, false),
            $contextMenuClipboard('sys_category', 6, null),
            $commit(['CB' => ['delete' => '1', 'pad' => 'normal']], $returnUrl('/content/records', 'id=6')),
            $records('id=6'),
            $wizard('id=1&sys_language_uid=0&colPos=0&uid_pid=1&returnUrl=' . $returnUrl('/web/layout', 'id=1')),
            $wizard('id=1&sys_language_uid=0&colPos=0&uid_pid=-2&returnUrl=' . $returnUrl('/web/layout', 'id=1')),
            $wizard('id=2&sys_language_uid=0&colPos=0&uid_pid=2&returnUrl=' . $returnUrl('/web/layout', 'id=2')),
            $wizard('id=3&sys_language_uid=0&colPos=2&uid_pid=-33&returnUrl=' . $returnUrl('/web/layout', 'id=3')),
            $wizard('id=4&sys_language_uid=1&colPos=0&uid_pid=4'),
            $wizard('id=999&colPos=0'),
            $wizard('id=1&colPos=0&action=unknown'),
            $wizard('id=1&sys_language_uid=0&returnUrl=' . $returnUrl('/web/layout', 'id=1')),
            $positionMap('id=1&sys_language_uid=0&returnUrl=' . $returnUrl('/web/layout', 'id=1'), ['defVals' => ['CType' => 'text'], 'saveAndClose' => '0']),
            $positionMap('id=2&sys_language_uid=0', ['defVals' => ['CType' => 'div'], 'saveAndClose' => '1']),
            $positionMap('id=3&sys_language_uid=1', ['defVals' => ['CType' => 'header', 'header' => 'Preset'], 'saveAndClose' => '0']),
            $newRecord('id=6&returnUrl=' . $returnUrl('/content/records', 'id=6')),
            $newRecord('id=1'),
            $newRecord('id=0'),
            $newRecord('id=6&pagesOnly=1'),
            $localization('record', 'recordType=pages&recordUid=4'),
            $localization('record', 'recordType=tt_content&recordUid=40'),
            $localization('record', 'recordType=pages'),
            $localization('record', 'recordType=tt_content&recordUid=9999'),
            $localization('targets', 'recordType=pages&recordUid=4'),
            $localization('sources', 'recordType=pages&recordUid=4&targetLanguage=2'),
            $localization('sources', 'recordType=pages&recordUid=4&targetLanguage=1'),
            $localization('sources', 'recordType=tt_content&recordUid=40&targetLanguage=2'),
            $localization('modes', 'recordType=pages&recordUid=4&targetLanguage=1&sourceLanguage=0'),
            $localization('modes', 'recordType=pages&recordUid=5&targetLanguage=1&sourceLanguage=0'),
            $localization('modes', 'recordType=be_users&recordUid=1&targetLanguage=1'),
            $localization('handlers', 'recordType=pages&recordUid=4&sourceLanguage=0&targetLanguage=1&mode=localize'),
            $localization('handlers', 'recordType=pages&recordUid=4&sourceLanguage=0&targetLanguage=1&mode=bogus'),
            $localization('content', 'pageUid=4&targetLanguage=1&sourceLanguage=0'),
            $localization('content', 'pageUid=2&targetLanguage=1&sourceLanguage=0'),
            $localize(['recordType' => 'pages', 'recordUid' => '4', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '1', 'localizationMode' => 'localize', 'localizationHandler' => 'manual', 'selectedRecordUids' => ['42']]]),
            $localize(['recordType' => 'pages', 'recordUid' => '5', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '1', 'localizationMode' => 'copy', 'localizationHandler' => 'manual', 'selectedRecordUids' => ['50', '54']]]),
            $localization('modes', 'recordType=pages&recordUid=5&targetLanguage=1&sourceLanguage=0'),
            $localize(['recordType' => 'sys_category', 'recordUid' => '1', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '2', 'localizationMode' => 'localize']]),
            $localize(['recordType' => 'sys_category', 'recordUid' => '1', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '2', 'localizationMode' => 'localize']]),
            $localize(['recordType' => 'sys_category', 'recordUid' => '2', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '2', 'localizationMode' => 'bogus']]),
            $localize(['recordType' => 'pages', 'recordUid' => '4']),
            $layout('id=4&languages%5B0%5D=1'),
            $records('id=6'),
            $moveElement('uid=1&originalPid=1&expandPage=1&returnUrl=' . $returnUrl('/web/layout', 'id=1')),
            $moveElement('uid=1&expandPage=2&contentOnly=1&makeCopy=1'),
            $moveElement('uid=30&expandPage=3&contentOnly=1'),
            $moveElement('uid=1&expandPage=999&contentOnly=1'),
            $process(['cmd' => ['tt_content' => [1 => ['move' => '-21']]], 'data' => ['tt_content' => [1 => ['colPos' => '0']]]]),
            $movePage('uid=7&table=pages&expandPage=6'),
            $movePage('uid=7&table=pages&expandPage=1&contentOnly=1&makeCopy=1'),
            $movePage('uid=7&table=pages&expandPage=7&contentOnly=1'),
            $process(['cmd' => ['pages' => [7 => ['move' => '-9']]]]),
            // rich text goes through the RTE transformation
            $process(['data' => ['tt_content' => [1 => ['bodytext' => "<p>Changed <b>bold</b> &amp; <a href=\"t3://page?uid=4\">linked</a></p>\n<script>alert(1)</script><p onclick=\"x()\">Second</p>"]]]]),
            $commit(['data' => ['tt_content' => ['NEW9e8d7c' => ['pid' => '1', 'CType' => 'text', 'header' => 'Rich', 'bodytext' => '<h2>Title</h2><ul><li>One</li></ul><p><span style="color:red">Red</span></p>']]]], $returnUrl('/web/layout', 'id=1')),
            // the page browser of the move wizards
            $ajax('/browser/page/tree/fetchConfiguration'),
            $ajax('/page/tree/fetchData', 'readOnly=1'),
            $ajax('/page/tree/filterData', 'readOnly=1&q=Home'),
        ];
        $editor = [
            $toggle('tt_content', '1', 'hide'),
            $toggle('tt_content', '90', 'hide'),
            $toggle('backend_layout', '1', 'hide'),
            $toggle('pages', '9', 'hide'),
            $commit(['data' => ['tt_content' => [2 => ['hidden' => 1]]]], $returnUrl('/web/layout', 'id=1')),
            $layout('id=1'),
            $commit(['data' => ['tt_content' => [90 => ['hidden' => 1]]]], $returnUrl('/web/layout', 'id=9')),
            $layout('id=9'),
            $process(['cmd' => ['tt_content' => [90 => ['delete' => 1]]]]),
            $process(['cmd' => ['tt_content' => [7 => ['delete' => 1]]]]),
            $process(['cmd' => ['tt_content' => [3 => ['delete' => 1]]]]),
            $process(['cmd' => ['tt_content' => [4 => ['move' => ['action' => 'paste', 'target' => -1, 'update' => ['colPos' => 0, 'sys_language_uid' => 0]]]]]]),
            $process(['data' => ['pages' => [4 => ['title' => 'Editor title']]]]),
            $process(['data' => ['pages' => [9 => ['title' => 'Not allowed']]]]),
            $tree(['data' => ['pages' => ['NEW1a2b3c' => ['pid' => '1', 'title' => 'Editor page', 'doktype' => '1']]]]),
            $tree(['data' => ['pages' => ['NEW4d5e6f' => ['pid' => '9', 'title' => 'Below read only', 'doktype' => '1']]]]),
            $tree(['cmd' => ['pages' => [5 => ['move' => '-8']]]]),
            $tree(['cmd' => ['pages' => [9 => ['move' => '6']]]]),
            $tree(['cmd' => ['pages' => [12 => ['delete' => '1']]]]),
            $layout('id=1'),
            $contextMenuClipboard('be_users', 1, true),
            $contextMenuClipboard('tt_content', 90, true),
            $contextMenu('table=tt_content&uid=1'),
            $layout('id=1'),
            $commit(['CB' => ['paste' => 'tt_content|-1', 'pad' => 'normal']], $returnUrl('/web/layout', 'id=1')),
            $layout('id=1'),
            $process(['CB' => ['paste' => 'tt_content|9', 'pad' => 'normal', 'update' => ['colPos' => 0, 'sys_language_uid' => 0]]]),
            $contextMenuClipboard('pages', 9, true),
            $contextMenu('table=pages&uid=6'),
            $commit(['CB' => ['paste' => 'pages|6', 'pad' => 'normal']], $returnUrl('/content/records', 'id=6')),
            $records('id=6'),
            $clipboardPanel(['table' => ''], 'getClipboardData'),
            $wizard('id=1&sys_language_uid=0&colPos=0&uid_pid=1&returnUrl=' . $returnUrl('/web/layout', 'id=1')),
            $wizard('id=9&sys_language_uid=0&colPos=0&uid_pid=9'),
            $newRecord('id=6&returnUrl=' . $returnUrl('/content/records', 'id=6')),
            $newRecord('id=9'),
            $newRecord('id=0'),
            $localization('targets', 'recordType=pages&recordUid=4'),
            $localization('modes', 'recordType=pages&recordUid=4&targetLanguage=1&sourceLanguage=0'),
            $localization('record', 'recordType=tt_content&recordUid=90'),
            $localize(['recordType' => 'pages', 'recordUid' => '4', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '2', 'localizationMode' => 'localize', 'selectedRecordUids' => ['41']]]),
            $localize(['recordType' => 'pages', 'recordUid' => '4', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '1', 'localizationMode' => 'localize', 'selectedRecordUids' => ['42']]]),
            $moveElement('uid=2&expandPage=9&contentOnly=1'),
            $movePage('uid=5&table=pages&expandPage=9&contentOnly=1'),
            $movePage('uid=9&table=pages&expandPage=1&contentOnly=1'),
            $ajax('/browser/page/tree/fetchConfiguration'),
            $ajax('/page/tree/fetchData', 'readOnly=1'),
        ];

        yield 'admin' => [array_merge($start('admin'), $admin)];
        yield 'editor' => [array_merge($start('editor'), $editor)];
        yield 'admin with wizard TSconfig' => [array_merge($start('admin'), [
            $layout('id=1'),
            $wizard('id=1&sys_language_uid=0&colPos=0&uid_pid=1'),
            $wizard('id=1&sys_language_uid=0&colPos=1&uid_pid=1'),
            $records('id=6'),
            $newRecord('id=6'),
        ]), ['admin' => implode("\n", [
            'page.mod.wizards.newContentElement.wizardItems.removeItems = menu',
            'page.mod.wizards.newContentElement.wizardItems.default.removeItems = textpic,image',
            'page.mod.wizards.newContentElement.wizardItems.special.elements.html.saveAndClose = 1',
            'page.TCEFORM.tt_content.CType.removeItems = bullets',
            'page.mod.web_list.deniedNewTables = sys_file_collection',
            'page.mod.wizards.newRecord.order = system,content',
        ])]];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/ModulesFixtures/modules.csv');
        $this->writeSiteConfiguration(
            'actions',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
                $this->buildLanguageConfiguration('FR', '/fr/', ['EN']),
            ],
        );
        $this->setUpFrontendRootPage(1, [], ['title' => 'Actions']);
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $tsConfig = []): void
    {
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
        $jar = [];
        $recorded = [];
        $bodies = [];
        foreach ($steps as $step) {
            [$method, $url] = $step;
            $options = $step[2] ?? [];
            $template = [
                'url' => $url,
                'body' => $options['body'] ?? null,
            ];
            $body = $this->resolvePlaceholders($options['body'] ?? null, $bodies);
            $url = $this->resolvePlaceholders($url, $bodies);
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
            $bodies[] = $response['body'] . "\n" . implode("\n", $response['headers']['location'] ?? []);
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
        file_put_contents(__DIR__ . '/../tests/fixtures/backend-actions.json', $json . "\n");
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
     * `{requestToken}` is the request token of the latest login form, `{token:<path>}` the route
     * token of the latest link to that path, also in JSON with escaped slashes.
     */
    private function resolvePlaceholders(mixed $value, array $bodies): mixed
    {
        if (is_array($value)) {
            return array_map(fn(mixed $item): mixed => $this->resolvePlaceholders($item, $bodies), $value);
        }
        if (!is_string($value)) {
            return $value;
        }
        $value = str_replace('{languageDomainCacheBust}', self::$languageDomainCacheBust, $value);
        return preg_replace_callback('/\\{(requestToken|token:[^}]+)\\}/', static function (array $placeholder) use ($bodies): string {
            $pattern = $placeholder[1] === 'requestToken'
                ? '/(?:name="__RequestToken" value="|"requestToken":")([^"]*)"/'
                : '#' . str_replace('/', '\\\\?/', preg_quote(substr($placeholder[1], 6), '#')) . '\\?token=([0-9a-f]+)#';
            foreach (array_reverse($bodies) as $body) {
                if (preg_match($pattern, $body, $matches)) {
                    return $matches[1];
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
        foreach (self::OBSERVED_TABLES as $table => [$columns, $order]) {
            $tables[$table] = $connection
                ->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY ' . $order)
                ->fetchAllAssociative();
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
            'sites' => ['actions' => file_get_contents($this->instancePath . '/typo3conf/sites/actions/config.yaml')],
            'files' => [],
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
            ],
        ];
    }
}
