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
use TYPO3\CMS\Core\Http\UploadedFile;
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
 * Records the backend parts of the file abstraction layer: the file storage tree, the Filelist
 * module (`media_management`), the file commands of `FileController` (`tce_file`, `file_process`,
 * `file_exists`) and `ResourceController`, the clipboard with files and the file context menu,
 * for an administrator, an editor with file mounts and file permissions from a group and a user
 * who may only read, through TYPO3's `Core\Http\Application`, with the database and the files of
 * `fileadmin/` after every request.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendFilesOracleTest.php
 */
final class BackendFilesOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['filelist', 'setup'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Files',
        ],
    ];

    private const PASSWORD = 'password';

    /**
     * The modification time of the files and folders the scenarios start with.
     */
    private const MTIME = 1767225600;

    /**
     * The files of `fileadmin/` the scenarios start with.
     */
    private const FILES = [
        'fileadmin/user_upload/notes.txt' => "Notes of the editor\n",
        'fileadmin/user_upload/Readme.md' => "# Readme\n\nSome text.\n",
        'fileadmin/user_upload/data.csv' => "a,b\n1,2\n",
        'fileadmin/user_upload/report 2.txt' => "Report two\n",
        'fileadmin/user_upload/report 10.txt' => "Report ten, the longest of the reports\n",
        'fileadmin/user_upload/.hidden.txt' => "hidden\n",
        'fileadmin/user_upload/sub/deep.txt' => "Deep\n",
        'fileadmin/user_upload/sub/nested/inner.txt' => "Inner\n",
        'fileadmin/user_upload/_temp_/cache.txt' => "Temporary\n",
        'fileadmin/documents/manual.txt' => "Manual\n",
        'fileadmin/documents/2024/q1.txt' => "Q1\n",
        'fileadmin/documents/9/nine.txt' => "Nine\n",
        'fileadmin/documents/10/ten.txt' => "Ten\n",
        'fileadmin/archive/old.txt' => "Old\n",
        'fileadmin/archive/_recycler_/trash.txt' => "Trash\n",
        'fileadmin/top.txt' => "Top level\n",
    ];

    /**
     * Empty folders of `fileadmin/` the scenarios start with.
     */
    private const FOLDERS = [
        'fileadmin/Images',
        'fileadmin/user_upload/empty',
    ];

    /**
     * The tables written after every request, with the columns and order they are compared in.
     */
    private const OBSERVED_TABLES = [
        'be_sessions' => ['*', 'ses_id'],
        'be_users' => ['uid, username, lastlogin, uc, user_settings', 'uid'],
        'sys_log' => ['*', 'uid'],
        'sys_registry' => ['*', 'uid'],
        'sys_file' => ['*', 'uid'],
        'sys_file_metadata' => ['*', 'uid'],
        'sys_file_processedfile' => ['*', 'uid'],
        'sys_filemounts' => ['*', 'uid'],
        'sys_history' => ['*', 'uid'],
        'sys_refindex' => ['*', 'hash'],
    ];

    private static array $environment = [];
    private static string $languageDomainCacheBust = '';
    private static array $scenarios = [];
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
        $ajax = static fn(string $path, string $queryString = '', string $method = 'GET', array $body = [], array $files = []): array => [
            $method,
            $https . '/typo3/ajax' . $path . '?token={token:/typo3/ajax' . $path . '}' . ($queryString !== '' ? '&' . $queryString : ''),
            array_filter(['body' => $body, 'files' => $files]),
        ];
        $start = static fn(string $username): array => [$loginPage, $login($username), $main];

        // the file storage tree
        $tree = static fn(string $queryString = ''): array => $ajax('/filestorage/tree/fetchData', $queryString);
        // `Tree.getUrl()` appends the encoded identifier of the node
        $children = static fn(string $identifier, int $depth): array => $tree('parent=' . rawurlencode($identifier) . '&depth=' . $depth);
        $filter = static fn(string $search): array => $ajax('/filestorage/tree/filterData', 'q=' . rawurlencode($search));
        $rootline = static fn(?string $identifier): array => $ajax('/filestorage/tree/fetchRootline', $identifier === null ? '' : 'identifier=' . rawurlencode($identifier));
        // the Filelist module
        $list = static fn(array $parameters = []): array => [
            'GET',
            $https . '/typo3/module/file/list?token={token:/typo3/module/file/list}' . ($parameters !== [] ? '&' . $query($parameters) : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $listForm = static fn(array $parameters, array $body): array => [
            'POST',
            $https . '/typo3/module/file/list?token={token:/typo3/module/file/list}&' . $query($parameters),
            ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => $body],
        ];
        // the return URL the JavaScript of the module passes
        $returnUrl = static fn(array $parameters): string => '/typo3/module/file/list?token={token:/typo3/module/file/list}&' . $query($parameters);
        // `FileController::processAjaxRequest()`, posted form encoded or as multipart form
        $process = static fn(array $body, array $files = []): array => $ajax('/file/process', '', 'POST', $body, $files);
        $exists = static fn(string $name, string $target): array => $ajax('/file/exists', $query(['fileName' => $name, 'fileTarget' => $target]));
        $rename = static fn(string $identifier, string $name): array => $ajax('/resource/rename', '', 'POST', ['identifier' => $identifier, 'resourceName' => $name]);
        // `FileController::mainAction()` (`tce_file`) as links and forms of the module call it
        // the placeholder of the return URL stays readable for `resolvePlaceholders()`
        $commit = static fn(array $parameters): array => [
            'GET',
            $https . '/typo3/file/commit?token={token:/typo3/file/commit}&' . str_replace(rawurlencode('{token:/typo3/module/file/list}'), '{token:/typo3/module/file/list}', $query($parameters)),
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $commitForm = static fn(array $body): array => [
            'POST',
            $https . '/typo3/file/commit?token={token:/typo3/file/commit}',
            ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => $body],
        ];
        $contextMenu = static fn(string $identifier, string $context = ''): array => $ajax('/context-menu', $query(array_filter(['table' => 'sys_file', 'uid' => $identifier, 'context' => $context])));
        $clipboardPanel = static fn(array $body, string $action = ''): array => [
            'POST',
            $https . '/typo3/clipboard/process?token={token:/typo3/clipboard/process}' . ($action !== '' ? '&action=' . $action : ''),
            ['body' => $body],
        ];
        $upload = static fn(string $name, string $content, string $type = 'text/plain'): array => ['name' => $name, 'type' => $type, 'content' => $content];

        $uploads = ['id' => '1:/user_upload/'];
        $treeSteps = [
            $tree(),
            $children('1:/user_upload/', 1),
            $children('1:/user_upload/sub/', 2),
            $children('1:/documents/', 1),
            $filter('deep'),
            $filter('q1'),
            $filter('nothing-matches'),
            $rootline('1:/user_upload/sub/nested/'),
            $rootline('1:/user_upload/'),
            $rootline('1:/does-not-exist/'),
            $rootline(null),
        ];
        $listSteps = [
            $list(),
            $list($uploads),
            $list($uploads + ['viewMode' => 'list']),
            $list($uploads + ['sortField' => 'size', 'sortDirection' => 'desc']),
            $list($uploads + ['sortField' => 'name', 'sortDirection' => 'asc']),
            $list($uploads + ['sortField' => 'fileext']),
            $list($uploads + ['sortField' => 'name']),
            $list(['id' => '1:/', 'searchTerm' => 'report']),
            $list(['id' => '1:/user_upload/sub/deep.txt']),
            $list(['id' => '1:/user_upload/sub/']),
            $list(['id' => '1:/documents/']),
            $list(['id' => '1:/does-not-exist/']),
            $list(['id' => '7:/']),
            $list($uploads + ['viewMode' => 'tiles']),
            $list($uploads + ['displayThumbs' => '0', 'clipBoard' => '1']),
            $ajax('/show/columns/selector', 'table=_FILE'),
            $ajax('/show/columns', '', 'POST', ['table' => '_FILE', 'selectedColumns' => ['name', 'size', 'record_type', 'tstamp', 'rw', '_REF_', 'title', 'description']]),
            $list($uploads + ['viewMode' => 'list']),
        ];
        $clipboardSteps = [
            $list($uploads + ['CB' => ['el' => ['_FILE|' . md5('1:/user_upload/notes.txt') => '1:/user_upload/notes.txt'], 'setCopyMode' => '1']]),
            $clipboardPanel(['table' => ''], 'getClipboardData'),
            $commit(['CB' => ['paste' => '_FILE|1:/user_upload/sub/', 'pad' => 'normal'], 'redirect' => $returnUrl($uploads)]),
            $list(['id' => '1:/user_upload/sub/']),
            $listForm($uploads, ['cmd' => 'copyMarked', 'CBC' => ['_FILE|' . md5('1:/user_upload/data.csv') => '1:/user_upload/data.csv', '_FILE|' . md5('1:/user_upload/sub/') => '1:/user_upload/sub/']]),
            $clipboardPanel(['table' => '_FILE'], 'getClipboardData'),
            $listForm($uploads, ['cmd' => 'removeMarked', 'CBC' => ['_FILE|' . md5('1:/user_upload/sub/') => '1:/user_upload/sub/']]),
            $list($uploads + ['CB' => ['setCopyMode' => '0']]),
            $commit(['CB' => ['paste' => '_FILE|1:/user_upload/empty/', 'pad' => 'normal'], 'redirect' => $returnUrl($uploads)]),
            $list(['id' => '1:/user_upload/empty/']),
            $clipboardPanel(['CB' => ['removeAll' => 'normal']], 'getClipboardData'),
        ];
        $commandSteps = [
            $exists('notes.txt', '1:/user_upload/'),
            $exists('missing.txt', '1:/user_upload/'),
            $process(['data' => ['newfolder' => [['data' => 'Created', 'target' => '1:/user_upload/']]]]),
            $process(['data' => ['newfolder' => [['data' => 'Created', 'target' => '1:/user_upload/']]]]),
            $process(['data' => ['newfolder' => [['data' => '', 'target' => '1:/user_upload/']]]]),
            $commitForm(['data' => ['newfolder' => [['data' => 'Second folder', 'target' => '1:/user_upload/']]], 'redirect' => $returnUrl($uploads)]),
            $list($uploads),
            $process(['data' => ['upload' => [['data' => '1', 'target' => '1:/user_upload/']]], 'overwriteExistingFiles' => 'cancel'], ['upload_1' => $upload('Uploaded file.txt', "Uploaded content\n")]),
            $process(['data' => ['upload' => [['data' => '1', 'target' => '1:/user_upload/']]], 'overwriteExistingFiles' => 'rename'], ['upload_1' => $upload('notes.txt', "Another note\n")]),
            $process(['data' => ['upload' => [['data' => '1', 'target' => '1:/user_upload/']]], 'overwriteExistingFiles' => 'replace'], ['upload_1' => $upload('data.csv', "x,y\n3,4\n", 'text/csv')]),
            $process(['data' => ['upload' => [['data' => '1', 'target' => '1:/user_upload/']]], 'overwriteExistingFiles' => 'cancel'], ['upload_1' => $upload('notes.txt', "Cancelled\n")]),
            $process(['data' => ['upload' => [['data' => '1', 'target' => '1:/user_upload/']]]], ['upload_1' => $upload('script.php', "<?php echo 1;\n", 'application/x-php')]),
            $process(['data' => ['upload' => [['data' => '1', 'target' => '1:/user_upload/']]]]),
            $rename('1:/user_upload/report 2.txt', 'report two.txt'),
            $rename('1:/user_upload/report two.txt', 'notes.txt'),
            $rename('1:/user_upload/Created/', 'Renamed'),
            $rename('1:/user_upload/missing.txt', 'x.txt'),
            $process(['data' => ['move' => [['data' => '1:/user_upload/Readme.md', 'target' => '1:/user_upload/sub/']]]]),
            $process(['data' => ['copy' => [['data' => '1:/user_upload/sub/nested/', 'target' => '1:/user_upload/Renamed/']]]]),
            $process(['data' => ['move' => [['data' => '1:/user_upload/Renamed/', 'target' => '1:/documents/']]]]),
            $process(['data' => ['copy' => [['data' => '1:/user_upload/sub/', 'target' => '1:/user_upload/sub/nested/']]]]),
            $commit(['data' => ['delete' => [['data' => '1:/user_upload/notes.txt', 'redirect' => $returnUrl($uploads)]]]]),
            $list($uploads),
            $commit(['data' => ['delete' => [['data' => '1:/user_upload/Second folder/', 'redirect' => $returnUrl($uploads)]]]]),
            $commit(['data' => ['delete' => [['data' => '1:/user_upload/gone.txt']]], 'redirect' => $returnUrl($uploads)]),
            $list($uploads),
            $listForm($uploads, ['cmd' => 'delete', 'CBC' => ['_FILE|' . md5('1:/user_upload/data.csv') => '1:/user_upload/data.csv']]),
            $tree(),
        ];
        $contextMenuSteps = [
            $contextMenu('1:/user_upload/notes.txt'),
            $contextMenu('1:/top.txt'),
            $contextMenu('1:/user_upload/', 'tree'),
            $contextMenu('1:/user_upload/'),
            $contextMenu('1:/', 'tree'),
            $contextMenu('1:/documents/manual.txt'),
            $contextMenu('1:/documents/'),
            $contextMenu('1:/does-not-exist.txt'),
        ];

        yield 'admin' => [array_merge(
            $start('admin'),
            $treeSteps,
            $listSteps,
            $clipboardSteps,
            $contextMenuSteps,
            $commandSteps,
            [$commit(['data' => ['delete' => [['data' => '1:/archive/old.txt']]], 'redirect' => $returnUrl(['id' => '1:/archive/'])]), $list(['id' => '1:/archive/'])],
        )];
        yield 'editor' => [array_merge(
            $start('editor'),
            $treeSteps,
            [
                $list(),
                $list($uploads + ['viewMode' => 'list']),
                $list(['id' => '1:/documents/']),
                $list(['id' => '1:/archive/']),
                $list(['id' => '1:/']),
                $list(['id' => '1:/user_upload/sub/', 'searchTerm' => 'txt']),
            ],
            $contextMenuSteps,
            [
                $process(['data' => ['newfolder' => [['data' => 'Editor folder', 'target' => '1:/user_upload/']]]]),
                $process(['data' => ['newfolder' => [['data' => 'Not allowed', 'target' => '1:/documents/']]]]),
                $process(['data' => ['newfolder' => [['data' => 'Outside', 'target' => '1:/archive/']]]]),
                $process(['data' => ['upload' => [['data' => '1', 'target' => '1:/user_upload/']]], 'overwriteExistingFiles' => 'cancel'], ['upload_1' => $upload('Editor upload.txt', "From the editor\n")]),
                $process(['data' => ['upload' => [['data' => '1', 'target' => '1:/documents/']]]], ['upload_1' => $upload('denied.txt', "Denied\n")]),
                $rename('1:/user_upload/notes.txt', 'editor notes.txt'),
                $rename('1:/documents/manual.txt', 'handbook.txt'),
                $rename('1:/user_upload/', 'uploads'),
                $process(['data' => ['copy' => [['data' => '1:/documents/manual.txt', 'target' => '1:/user_upload/']]]]),
                $process(['data' => ['move' => [['data' => '1:/user_upload/data.csv', 'target' => '1:/documents/']]]]),
                $commit(['data' => ['delete' => [['data' => '1:/documents/manual.txt', 'redirect' => $returnUrl(['id' => '1:/documents/'])]]]]),
                $commit(['data' => ['delete' => [['data' => '1:/user_upload/Editor folder/', 'redirect' => $returnUrl($uploads)]]]]),
                $commit(['data' => ['delete' => [['data' => '1:/archive/old.txt']]], 'redirect' => $returnUrl($uploads)]),
                $list($uploads),
                $tree(),
            ],
        )];
        yield 'reader' => [array_merge(
            $start('reader'),
            [
                $tree(),
                $list(),
                $list($uploads + ['viewMode' => 'list']),
                $contextMenu('1:/user_upload/notes.txt'),
                $contextMenu('1:/user_upload/', 'tree'),
                $process(['data' => ['newfolder' => [['data' => 'Reader folder', 'target' => '1:/user_upload/']]]]),
                $rename('1:/user_upload/notes.txt', 'reader.txt'),
                $commit(['data' => ['delete' => [['data' => '1:/user_upload/notes.txt']]], 'redirect' => $returnUrl($uploads)]),
                $list($uploads),
            ],
        )];
        yield 'admin with user TSconfig' => [array_merge(
            $start('admin'),
            [
                $tree(),
                $list($uploads),
                $list($uploads + ['viewMode' => 'list']),
                $list($uploads + ['currentPage' => '2']),
                $list($uploads + ['currentPage' => '9']),
                $list($uploads + ['displayThumbs' => '0']),
                $contextMenu('1:/user_upload/notes.txt'),
                $contextMenu('1:/user_upload/', 'tree'),
            ],
        ), ['admin' => implode("\n", [
            'options.file_list.filesPerPage = 3',
            'options.file_list.enableDisplayThumbnails = selectable',
            'options.file_list.enableClipBoard = activated',
            'options.file_list.primaryActions = view,rename,delete',
            'options.file_list.displayColumnSelector = 0',
            'options.file_list.fileDownload.enabled = 0',
            'options.defaultResourcesViewMode = list',
            'options.folderTree.label.1:/user_upload/.label = Main uploads',
            'options.folderTree.label.1:/user_upload/.color = #00ff00',
            'options.contextMenu.table.sys_file.disableItems = delete,rename',
        ])]];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/FilesFixtures/files.csv');
        $this->writeSiteConfiguration(
            'files',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            ],
        );
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        GeneralUtility::rmdir($this->instancePath . '/typo3temp/assets/_processed_', true);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin');
        foreach (self::FOLDERS as $folder) {
            GeneralUtility::mkdir_deep($this->instancePath . '/' . $folder);
        }
        foreach (self::FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, $content);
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
        foreach ($steps as $index => $step) {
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
                'files' => $this->uploadedFiles($options['files'] ?? [], $index),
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
                'files' => $this->fileSystem(),
            ];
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
            ['environment' => self::$environment, 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/backend-files.json', $json . "\n");
    }

    /**
     * Writes the uploaded files of a step to temporary files with the modification time of the
     * scenario's files; the request moves them into the storage.
     */
    private function uploadedFiles(array $files, int $index): array
    {
        $uploaded = [];
        foreach ($files as $field => $file) {
            $path = Environment::getVarPath() . '/transient/upload-' . $index . '-' . $field;
            GeneralUtility::mkdir_deep(dirname($path));
            file_put_contents($path, $file['content']);
            touch($path, self::MTIME);
            clearstatcache();
            $uploaded[$field] = [
                'path' => $path,
                'name' => $file['name'],
                'type' => $file['type'],
                'size' => strlen($file['content']),
                'content' => $file['content'],
            ];
        }
        return $uploaded;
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
            if ($request['files'] !== []) {
                $uploadedFiles = [];
                foreach ($request['files'] as $field => $file) {
                    $uploadedFiles[$field] = new UploadedFile($file['path'], $file['size'], UPLOAD_ERR_OK, $file['name'], $file['type']);
                }
                $serverRequest = $serverRequest->withUploadedFiles($uploadedFiles);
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
            'sites' => ['files' => file_get_contents($this->instancePath . '/typo3conf/sites/files/config.yaml')],
            'mtime' => self::MTIME,
            'backendIconsCacheIdentifier' => $this->get(IconRegistry::class)->getBackendIconsCacheIdentifier(),
            'javaScriptLanguageDomainCacheIdentifier' => $cacheIdentifier->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString(),
            'importMaps' => $importMaps,
            'tca' => $GLOBALS['TCA'],
            'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize(),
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
