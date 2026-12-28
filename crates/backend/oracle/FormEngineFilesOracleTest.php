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
use TYPO3\CMS\Core\Http\UploadedFile;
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

require_once __DIR__ . '/../../schema/oracle/StoredSchema.php';

/**
 * Records FAL in FormEngine and around it: file fields (`FilesControlContainer`,
 * `FileReferenceContainer`, the AJAX routes of file references), the image manipulation element
 * and its wizard, the element browser (files, folders, records, creating folders and files),
 * thumbnails (FormEngine, Page module, Filelist, uploads, `/typo3/image/process`), editing file
 * metadata and the file editor, for an administrator and an editor with a file mount, through
 * TYPO3's `Core\Http\Application`, with the database and the files of `fileadmin/` after every
 * request. Image processing is disabled (`GFX.processor_enabled`), as on a server without
 * GraphicsMagick or ImageMagick: processed images use their original file.
 *
 * Placeholders of the request templates are resolved from the responses before:
 * `{requestToken}`, `{token:<path>}`, `{location}`, `{formAction}`, `{popViewId}`,
 * `{slugSignature}`, `{new:<table>}`, `{context:<object group>}` (the signed configuration of a
 * file field or an inline field as the JavaScript sends it, `~` stands for NEW ids),
 * `{imageManipulation:arguments|signature}` (the payload of the latest image manipulation
 * trigger) and `{imageProcess}` (the latest processing URL of a thumbnail).
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/FormEngineFilesOracleTest.php
 */
class FormEngineFilesOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'rte_ckeditor', 'filelist', 'setup'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust FAL forms',
        ],
        'GFX' => [
            'processor_enabled' => false,
        ],
    ];

    protected const FIXTURE = 'form-engine-files.json';

    protected const SITE = 'files';

    protected const PASSWORD = 'password';

    /**
     * The modification time of the files and folders the scenarios start with.
     */
    protected const MTIME = 1767225600;

    /** The folders whose files are recorded. */
    protected const FILE_ROOTS = ['fileadmin', 'typo3temp/assets/_processed_'];

    private const IMAGES = 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/';

    /**
     * The files of `fileadmin/` the scenarios start with, in the order they are indexed (their
     * `sys_file` uid): content or `@<path below the repository>`.
     */
    private const FILES = [
        'fileadmin/user_upload/image.jpg' => '@' . self::IMAGES . 'file.jpg',
        'fileadmin/user_upload/logo.png' => '@' . self::IMAGES . 'file.png',
        'fileadmin/user_upload/photo.gif' => '@' . self::IMAGES . 'file.gif',
        'fileadmin/user_upload/notes.txt' => "Notes of the editor\n",
        'fileadmin/user_upload/big.png' => '@' . self::IMAGES . 'GraphicalFunctionsResize.png',
        'fileadmin/user_upload/drawing.svg' => '@' . self::IMAGES . 'file.svg',
        'fileadmin/user_upload/sub/inner.jpg' => '@' . self::IMAGES . 'file.jpg',
        'fileadmin/documents/manual.txt' => "Manual\n",
    ];

    /**
     * Empty folders of `fileadmin/` the scenarios start with.
     */
    private const FOLDERS = [
        'fileadmin/user_upload/empty',
    ];

    /**
     * The file references the scenarios start with.
     */
    private const REFERENCES = [
        ['uid' => 1, 'pid' => 1, 'uid_local' => 1, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 1, 'alternative' => 'Alternative of the reference', 'crop' => '{"default":{"cropArea":{"x":0.1,"y":0.1,"width":0.5,"height":0.5},"selectedRatio":"NaN","focusArea":null}}'],
        ['uid' => 2, 'pid' => 1, 'uid_local' => 2, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 2],
        ['uid' => 3, 'pid' => 1, 'uid_local' => 3, 'uid_foreign' => 2, 'tablenames' => 'tt_content', 'fieldname' => 'image', 'sorting_foreign' => 1, 'hidden' => 1],
        ['uid' => 4, 'pid' => 1, 'uid_local' => 4, 'uid_foreign' => 4, 'tablenames' => 'tt_content', 'fieldname' => 'media', 'sorting_foreign' => 1, 'title' => 'The notes'],
        ['uid' => 5, 'pid' => 1, 'uid_local' => 1, 'uid_foreign' => 5, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 1, 'sys_language_uid' => 1, 'l10n_parent' => 1],
    ];

    /**
     * The tables written after every request, with the columns and order they are compared in.
     */
    protected const OBSERVED_TABLES = [
        'be_sessions' => ['*', 'ses_id'],
        'be_users' => ['uid, username, lastlogin, uc, user_settings', 'uid'],
        'sys_log' => ['*', 'uid'],
        'sys_registry' => ['*', 'uid'],
        'sys_lockedrecords' => ['*', 'uid'],
        'sys_history' => ['*', 'uid'],
        'sys_refindex' => ['*', 'hash'],
        'tt_content' => ['*', 'uid'],
        'sys_file' => ['*', 'uid'],
        'sys_file_metadata' => ['*', 'uid'],
        'sys_file_reference' => ['*', 'uid'],
        'sys_file_processedfile' => ['*', 'uid'],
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
        $layout = static fn(string $queryString, bool $compare = true): array => [
            'GET',
            $https . '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&' . $queryString,
            ['headers' => ['Referer' => $https . '/typo3/main'], 'compare' => $compare],
        ];
        $returnUrl = static fn(int $id): string => '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&id=' . $id;
        // what the edit links of the Page module point to
        $edit = static fn(string $queryString, int $returnTo = 1): array => [
            'GET',
            $https . '/typo3/record/edit?token={token:/typo3/record/edit}&' . $queryString
                . '&returnUrl=%2Ftypo3%2Fmodule%2Fweb%2Flayout%3Ftoken%3D{token:/typo3/module/web/layout}%26id%3D' . $returnTo,
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $follow = ['GET', $https . '{location}', ['headers' => ['Referer' => $https . '/typo3/main']]];
        // a submission of the latest form with its hidden fields and the fields given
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
        $start = static fn(string $username): array => [$loginPage, $login($username), $main, $layout('id=1', false)];
        $ajax = static fn(string $path, string $queryString = '', string $method = 'GET', array $body = [], array $files = []): array => [
            $method,
            $https . '/typo3/ajax' . $path . '?token={token:/typo3/ajax' . $path . '}' . ($queryString !== '' ? '&' . $queryString : ''),
            array_filter(['body' => $body, 'files' => $files]),
        ];
        // the AJAX routes of file references as `AjaxDispatcher` posts them
        $reference = static fn(string $action, string $objectGroup, array $arguments): array => $ajax(
            '/file/reference/' . $action,
            '',
            'POST',
            ['ajax' => $arguments + ['context' => '{context:' . $objectGroup . '}']],
        );
        $imageManipulation = $ajax('/wizard/image-manipulation', '', 'POST', [
            'arguments' => '{imageManipulation:arguments}',
            'signature' => '{imageManipulation:signature}',
        ]);
        $imageProcess = ['GET', $https . '{imageProcess}', ['headers' => ['Referer' => $https . '/typo3/main']]];
        // the element browser in the modal of FormEngine or the Filelist
        $browse = static fn(array $parameters): array => [
            'GET',
            $https . '/typo3/wizard/record/browse?token={token:/typo3/wizard/record/browse}&' . $query($parameters),
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $list = static fn(array $parameters = []): array => [
            'GET',
            $https . '/typo3/module/file/list?token={token:/typo3/module/file/list}' . ($parameters !== [] ? '&' . $query($parameters) : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $upload = static fn(string $name, string $file, string $type): array => ['name' => $name, 'type' => $type, 'content' => '@' . $file];
        $process = static fn(array $body, array $files = []): array => $ajax('/file/process', '', 'POST', $body, $files);
        $fileEdit = static fn(string $target): array => [
            'GET',
            $https . '/typo3/file/editcontent?token={token:/typo3/file/editcontent}&' . str_replace(rawurlencode('{token:/typo3/module/file/list}'), '{token:/typo3/module/file/list}', $query([
                'target' => $target,
                'returnUrl' => '/typo3/module/file/list?token={token:/typo3/module/file/list}&id=1:/user_upload/',
            ])),
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $commitForm = static fn(array $body): array => [
            'POST',
            $https . '/typo3/file/commit?token={token:/typo3/file/commit}',
            ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => $body],
        ];

        $assets = 'data-1-tt_content-1-assets-sys_file_reference';
        $emptyAssets = 'data-1-tt_content-3-assets-sys_file_reference';
        $imageExtensions = 'gif,jpg,jpeg,tif,tiff,bmp,pcx,tga,png,pdf,ai,svg,webp,avif';
        $fileBrowser = ['mode' => 'file', 'allowedTypes' => $imageExtensions, 'irreObjectId' => $emptyAssets, 'useEvents' => '0'];
        $uploads = ['id' => '1:/user_upload/'];

        $formSteps = [
            // existing file references: collapsed with thumbnails, then one expanded
            $edit('edit%5Btt_content%5D%5B1%5D=edit'),
            $reference('details', $assets, ['0' => $assets . '-1']),
            $imageManipulation,
            $reference('expandcollapse', $assets, ['0' => $assets . '-1', '1' => '1', '2' => '']),
            $edit('edit%5Btt_content%5D%5B1%5D=edit'),
            $imageProcess,
            $submit(['data' => [
                'tt_content' => ['1' => ['assets' => '2,1']],
                'sys_file_reference' => ['1' => [
                    'crop' => '{"default":{"cropArea":{"x":0,"y":0,"width":0.5,"height":1},"selectedRatio":"NaN","focusArea":null}}',
                    'title' => 'Own title',
                    'hidden' => '0',
                ]],
            ], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            $reference('expandcollapse', $assets, ['0' => $assets . '-1', '1' => '', '2' => '1']),
            // an image added through the file browser
            $edit('edit%5Btt_content%5D%5B3%5D=edit'),
            $browse($fileBrowser),
            $browse($fileBrowser + ['expandFolder' => '1:/user_upload/']),
            $browse($fileBrowser + ['expandFolder' => '1:/user_upload/', 'viewMode' => 'list']),
            $browse($fileBrowser + ['expandFolder' => '1:/user_upload/', 'searchTerm' => 'image']),
            $reference('create', $emptyAssets, ['0' => $emptyAssets, '1' => '5']),
            $submit(['data' => [
                'tt_content' => ['3' => ['assets' => '{new:sys_file_reference}']],
                'sys_file_reference' => ['{new:sys_file_reference}' => [
                    'pid' => '1',
                    'uid_local' => 'sys_file_5',
                    'crop' => '{"default":{"cropArea":{"x":0.25,"y":0,"width":0.5,"height":1},"selectedRatio":"NaN","focusArea":null}}',
                ]],
            ], '_savedok' => '1', 'doSave' => '1']),
            $follow,
            $layout('id=1'),
            $imageProcess,
            // the other file fields and the translated element
            $edit('edit%5Btt_content%5D%5B2%5D=edit'),
            $edit('edit%5Btt_content%5D%5B4%5D=edit'),
            $edit('edit%5Btt_content%5D%5B5%5D=edit'),
        ];
        $metadataSteps = [
            $edit('edit%5Bsys_file_metadata%5D%5B1%5D=edit'),
            $submit(['data' => ['sys_file_metadata' => ['1' => ['title' => 'Changed title', 'alternative' => 'Changed alternative']]], '_savedok' => '1', 'doSave' => '1']),
            $follow,
        ];
        $browserSteps = [
            $browse(['mode' => 'folder', 'expandFolder' => '1:/user_upload/']),
            $browse(['mode' => 'db', 'allowedTypes' => 'tt_content', 'fieldReference' => 'data[tt_content][6][records]', 'expandPage' => '1']),
            $browse(['mode' => 'db', 'allowedTypes' => 'tt_content', 'fieldReference' => 'data[tt_content][6][records]']),
        ];
        $fileListSteps = [
            $list($uploads),
            $list($uploads + ['viewMode' => 'list']),
            $browse(['expandFolder' => '1:/user_upload/', 'mode' => 'create_folder']),
            $browse(['expandFolder' => '1:/user_upload/', 'mode' => 'create_file']),
            $process(['data' => ['upload' => [['data' => '1', 'target' => '1:/user_upload/']]], 'overwriteExistingFiles' => 'cancel'], ['upload_1' => $upload('uploaded.png', self::IMAGES . 'file.png', 'image/png')]),
            $fileEdit('1:/user_upload/notes.txt'),
            $commitForm(['data' => ['editfile' => [['data' => "Edited notes\n", 'target' => '1:/user_upload/notes.txt']]], 'redirect' => '/typo3/module/file/list?token={token:/typo3/module/file/list}&id=1:/user_upload/']),
            $ajax('/wizard/localization/localize', '', 'POST', ['recordType' => 'sys_file_metadata', 'recordUid' => '1', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '1', 'localizationMode' => 'localize']]),
        ];

        yield 'admin' => [array_merge($start('admin'), $formSteps, $metadataSteps, $browserSteps, $fileListSteps)];
        yield 'editor' => [array_merge($start('editor'), $formSteps, $metadataSteps, $browserSteps, $fileListSteps)];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->provideInstance();
    }

    protected function provideInstance(): void
    {
        $this->importCSVDataSet(__DIR__ . '/FormEngineFilesFixtures/files.csv');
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
            file_put_contents($this->instancePath . '/' . $file, self::content($content));
        }
        $this->touchFiles();
        // index the files in their order, the metadata of the first image has texts
        $storage = $this->get(StorageRepository::class)->findByUid(1);
        foreach (array_keys(self::FILES) as $file) {
            $storage->getFile(substr($file, strlen('fileadmin')));
        }
        $connectionPool = $this->get(ConnectionPool::class);
        $connectionPool->getConnectionForTable('sys_file_metadata')->update(
            'sys_file_metadata',
            ['title' => 'Title of the image', 'alternative' => 'Alternative of the image', 'description' => 'Description of the image'],
            ['file' => 1]
        );
        foreach (self::REFERENCES as $reference) {
            $connectionPool->getConnectionForTable('sys_file_reference')->insert('sys_file_reference', $reference + ['tstamp' => 1700000000, 'crdate' => 1700000000]);
        }
    }

    /**
     * Gives the files and folders of `fileadmin/` the modification time of the scenarios.
     */
    protected function touchFiles(): void
    {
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

    /**
     * The configuration files of the site.
     */
    protected function siteFiles(): array
    {
        return ['config.yaml' => file_get_contents($this->instancePath . '/typo3conf/sites/' . static::SITE . '/config.yaml')];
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
        $lastTables = [];
        $lastFiles = [];
        foreach ($steps as $index => $step) {
            [$method, $url] = $step;
            $options = $step[2] ?? [];
            $template = [
                'url' => $url,
                'body' => $options['body'] ?? null,
            ];
            foreach ($options['sql'] ?? [] as $statement) {
                $connection->executeStatement($statement);
            }
            $body = $this->resolvePlaceholders($options['body'] ?? null, $bodies, $locations);
            $url = $this->resolvePlaceholders($url, $bodies, $locations);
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
            ] + array_intersect_key($options, ['sql' => 0]);
            $response = $this->executeRequest($request);
            $jar = $this->updateJar($jar, $response['headers']['Set-Cookie'] ?? []);
            $location = implode("\n", $response['headers']['location'] ?? []);
            $bodies[] = $response['body'] . "\n" . $location;
            if ($location !== '') {
                $locations[] = $location;
            }
            // Tables and files are recorded when the step changed them. The session is always: the step that changes
            // its time depends on the speed of the recording, which differs between the database systems.
            $tables = $this->observedTables();
            $currentFiles = $this->fileSystem();
            $recorded[] = [
                'request' => $request,
                'response' => $request['compare'] ? $response : ['body' => ''] + $response,
                'database' => array_filter($tables, static fn(array $rows, string $table): bool => $table === 'be_sessions' || $rows !== ($lastTables[$table] ?? null), ARRAY_FILTER_USE_BOTH),
            ] + ($currentFiles !== $lastFiles ? ['files' => $currentFiles] : []);
            $lastTables = $tables;
            $lastFiles = $currentFiles;
        }

        self::$scenarios[$this->dataName()] = [
            'tsConfig' => $tsConfig,
            'database' => $database,
            'files' => $files,
            'site' => $this->siteFiles(),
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
        file_put_contents(__DIR__ . '/../tests/fixtures/' . static::FIXTURE, $json . "\n");
    }

    /**
     * Writes the uploaded files of a step to temporary files with the modification time of the
     * scenario's files; the request moves them into the storage.
     */
    private function uploadedFiles(array $files, int $index): array
    {
        $uploaded = [];
        foreach ($files as $field => $file) {
            $content = self::content($file['content']);
            $path = Environment::getVarPath() . '/transient/upload-' . $index . '-' . $field;
            GeneralUtility::mkdir_deep(dirname($path));
            file_put_contents($path, $content);
            touch($path, self::MTIME);
            clearstatcache();
            $uploaded[$field] = [
                'path' => $path,
                'name' => $file['name'],
                'type' => $file['type'],
                'size' => strlen($content),
                'content' => base64_encode($content),
            ];
        }
        return $uploaded;
    }

    /**
     * Resolves the placeholders of a request template, in values and keys.
     */
    protected function resolvePlaceholders(mixed $value, array $bodies, array $locations): mixed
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
        return preg_replace_callback('/\\{(requestToken|token:[^}]+|location|formAction|popViewId|slugSignature|new:[a-z_]+|context:[^}]+|imageManipulation:[a-z]+|imageProcess)\\}/', static function (array $placeholder) use ($bodies, $locations): string {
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
            } elseif ($name === 'slugSignature') {
                $pattern = '/"signature":"([0-9a-f]{40})","command":"/';
            } elseif (str_starts_with($name, 'new:')) {
                $pattern = '/data\[' . preg_quote(substr($name, 4), '/') . '\]\[(NEW[0-9a-zA-Z]+)\]/';
            } elseif (str_starts_with($name, 'context:')) {
                // `JSON.stringify()` of the context in `TYPO3.settings.FormEngineInline`
                $pattern = '/"' . str_replace('~', 'NEW[0-9a-zA-Z]+', preg_quote(substr($name, 8), '/')) . '":\{(?:"min"|"top"):.*?"context":(\{"config":"(?:[^"\\\\]|\\\\.)*","hmac":"[0-9a-f]+"\})/';
                $transform = static fn(string $value): string => (string)json_encode(json_decode($value, true), JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
            } elseif (str_starts_with($name, 'imageManipulation:')) {
                $pattern = '/data-payload="([^"]*)"/';
                $key = substr($name, 18);
                $transform = static fn(string $value): string => (string)(json_decode(htmlspecialchars_decode($value), true)[$key] ?? '');
            } elseif ($name === 'imageProcess') {
                $pattern = '#(\\\\?/typo3\\\\?/image\\\\?/process\?token=[0-9a-f]+&(?:amp;)?id=[0-9]+)#';
                $transform = static fn(string $value): string => str_replace(['\\/', '&amp;'], ['/', '&'], $value);
            } else {
                $pattern = '#' . str_replace('/', '\\\\?/', preg_quote(substr($name, 6), '#')) . '\\?token=([0-9a-f]+)#';
            }
            foreach (array_reverse($bodies) as $body) {
                // the HTML of FormEngine's AJAX responses is the `data` of their JSON
                $json = json_decode(explode("\n", $body)[0], true);
                $texts = is_array($json) && is_string($json['data'] ?? null) ? [$body, $json['data']] : [$body];
                foreach ($texts as $text) {
                    if (preg_match($pattern, $text, $matches)) {
                        return $transform($matches[1]);
                    }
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
    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = [];
        foreach (static::OBSERVED_TABLES as $table => [$columns, $order]) {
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
    protected function fileSystem(): array
    {
        clearstatcache();
        $entries = [];
        foreach (static::FILE_ROOTS as $root) {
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
                if (!file_exists($path->getPathname())) {
                    // A symbolic link to a deleted file
                    continue;
                }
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

    protected function environment(): array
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
            'site' => static::SITE,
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
